// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

// Reuse the driver's PTX JIT and context setup in this benchmark translation
// unit. The archive's original driver still serves the current-runtime arms.
#define briev_dev_cuda benchmark_cuda_driver
#define briev_cuda_prepare bench_cuda_prepare
#define briev_cuda_prepared_io bench_cuda_prepared_io
#define briev_cuda_prepared_dispatch bench_cuda_prepared_dispatch
#define briev_cuda_request_prepared_context benchmark_briev_cuda_request_prepared_context
#define briev_cuda_can_batch benchmark_briev_cuda_can_batch
#define briev_cuda_submit_batch benchmark_briev_cuda_submit_batch
#define briev_cuda_record_batch benchmark_briev_cuda_record_batch
#define briev_cuda_replay_batch benchmark_briev_cuda_replay_batch
#define briev_cuda_drop_batch benchmark_briev_cuda_drop_batch
void briev_cuda_drop_batch(void *recording);
#include "../../lib/runtime/briev_dev_cuda.c"
#undef briev_cuda_drop_batch
#undef briev_cuda_replay_batch
#undef briev_cuda_record_batch
#undef briev_cuda_submit_batch
#undef briev_cuda_can_batch
#undef briev_cuda_request_prepared_context
#undef briev_cuda_prepared_dispatch
#undef briev_cuda_prepared_io
#undef briev_cuda_prepare
#undef briev_dev_cuda

typedef struct CUgraph_st *Graph;
typedef struct CUgraphExec_st *GraphExec;
typedef struct CUgraphNode_st *GraphNode;

typedef struct {
    BrievCudaKernel *kernels[3];
    unsigned char *mapped;
    CUdeviceptr work;
    Graph graph;
    GraphExec replay;
    uint64_t launches;
    int (*upload)(CUdeviceptr, const void *, size_t, CUstream);
    int (*download)(void *, CUdeviceptr, size_t, CUstream);
    int (*launch_graph)(GraphExec, CUstream);
    int (*destroy_graph)(Graph);
    int (*destroy_replay)(GraphExec);
} CudaTrace;

static void check_cuda(int result, const char *operation) {
    if (result == CUDA_SUCCESS) return;
    const char *error = "unknown CUDA error";
    if (p_cuGetErrorString) p_cuGetErrorString(result, &error);
    fprintf(stderr, "%s failed (%d): %s\n", operation, result, error ? error : "unknown CUDA error");
    exit(2);
}

#define CUDA_CHECK(call) check_cuda((call), #call)

static void *cuda_symbol(const char *name) {
    void *symbol = dlsym(cu_lib, name);
    require(symbol != NULL, name);
    return symbol;
}

// 2026-11-30: async v2 copies and Graph capture need a modern context
// and full-width device allocations. The production legacy entry points
// remain the baseline. Both direct and captured traces use this same setup.
static void open_cuda_trace(const char *wanted_uuid) {
    require(briev_dev_cuda_available(), "CUDA trace needs an available device");
    int visible = 0;
    CUDA_CHECK(p_cuDeviceGetCount(&visible));
    require(visible == 1, "pin CUDA trace to one visible device");
    CUDA_CHECK(p_cuDeviceGet(&cu_device, 0));
    struct { uint8_t bytes[16]; } device_id;
    int (*get_uuid)(void *, CUdevice) = cuda_symbol("cuDeviceGetUuid_v2");
    CUDA_CHECK(get_uuid(&device_id, cu_device));
    char uuid[37];
    device_uuid(device_id.bytes, uuid);
    require(!strcmp(uuid, wanted_uuid), "CUDA selected a different UUID from Vulkan");
    CUDA_CHECK(p_cuDeviceGetName(cu_device_name, sizeof(cu_device_name), cu_device));
    printf("# CUDA device=%s uuid=%s\n", cu_device_name, uuid);
    int (*retain)(CUcontext *, CUdevice) = cuda_symbol("cuDevicePrimaryCtxRetain");
    int (*set_current)(CUcontext) = cuda_symbol("cuCtxSetCurrent");
    CUcontext context = NULL;
    CUDA_CHECK(retain(&context, cu_device));
    CUDA_CHECK(set_current(context));
    CUDA_CHECK(p_cuStreamCreate(&cu_stream, 1 /* CU_STREAM_NON_BLOCKING */));
}

static void setup_cuda_trace(CudaTrace *trace, const char *wanted_uuid) {
    open_cuda_trace(wanted_uuid);
    trace->upload = cuda_symbol("cuMemcpyHtoDAsync_v2");
    trace->download = cuda_symbol("cuMemcpyDtoHAsync_v2");
    for (size_t i = 0; i < 3; ++i) {
        void *kernel = NULL;
        require(!descs[i].shared_bytes && descs[i].block_threads &&
            briev_dev_cuda_create_kernel(descs[i].ptx, descs[i].ptx_size, &kernel),
            "CUDA trace needs three plain PTX kernels with known geometry");
        trace->kernels[i] = kernel;
    }
    void *host = NULL;
    int (*alloc_host)(void **, size_t, unsigned) = cuda_symbol("cuMemHostAlloc");
    int (*alloc_device)(CUdeviceptr *, size_t) = cuda_symbol("cuMemAlloc_v2");
    CUDA_CHECK(alloc_host(&host, descs[0].program_bytes, 0));
    trace->mapped = host;
    memset(host, 0, descs[0].program_bytes);
    CUDA_CHECK(alloc_device(&trace->work, descs[0].program_bytes));
    CUDA_CHECK(trace->upload(trace->work, host, descs[0].program_bytes, cu_stream));
    CUDA_CHECK(p_cuStreamSynchronize(cu_stream));
}

// One serial trace with fixed addresses and sizes. The caller supplies
// changing bytes in the pinned range after the previous call has completed.
static void enqueue_cuda_trace(CudaTrace *trace, const BrievField *input,
                               const BrievField *output, int omit_first) {
    size_t bytes = input->count * input->elem_bytes;
    CUDA_CHECK(trace->upload(trace->work + input->proj_offset,
        trace->mapped + input->proj_offset, bytes, cu_stream));
    for (size_t i = omit_first ? 1 : 0; i < 3; ++i) {
        unsigned block = descs[i].block_threads;
        unsigned grid = (unsigned)((input->count + block - 1) / block);
        void *params[] = { &trace->work };
        CUDA_CHECK(p_cuLaunchKernel(trace->kernels[i]->func, grid, 1, 1, block, 1, 1,
            descs[i].shared_bytes, cu_stream, params, NULL));
    }
    CUDA_CHECK(trace->download(trace->mapped + output->proj_offset,
        trace->work + output->proj_offset, bytes, cu_stream));
}

static void check_graph_nodes(Graph graph, size_t expected_kernels) {
    int (*get_nodes)(Graph, GraphNode *, size_t *) = cuda_symbol("cuGraphGetNodes");
    int (*get_type)(GraphNode, int *) = cuda_symbol("cuGraphNodeGetType");
    size_t count = 0;
    CUDA_CHECK(get_nodes(graph, NULL, &count));
    require(count == expected_kernels + 2, "captured CUDA Graph has unexpected node count");
    GraphNode nodes[5];
    CUDA_CHECK(get_nodes(graph, nodes, &count));
    size_t kernels = 0, copies = 0;
    for (size_t i = 0; i < count; ++i) {
        int type = -1;
        CUDA_CHECK(get_type(nodes[i], &type));
        kernels += type == 0; /* CU_GRAPH_NODE_TYPE_KERNEL */
        copies += type == 1; /* CU_GRAPH_NODE_TYPE_MEMCPY */
    }
    require(kernels == expected_kernels && copies == 2, "CUDA Graph must capture both transfers");
    printf("# graph_nodes=%zu\n", count);
}

static void prepare_cuda_graph(CudaTrace *trace, const BrievField *input,
                               const BrievField *output, int omit_first) {
    int (*begin_capture)(CUstream, int) = cuda_symbol("cuStreamBeginCapture_v2");
    int (*end_capture)(CUstream, Graph *) = cuda_symbol("cuStreamEndCapture");
    int (*instantiate)(GraphExec *, Graph, unsigned long long) =
        cuda_symbol("cuGraphInstantiateWithFlags");
    trace->launch_graph = cuda_symbol("cuGraphLaunch");
    trace->destroy_graph = cuda_symbol("cuGraphDestroy");
    trace->destroy_replay = cuda_symbol("cuGraphExecDestroy");
    CUDA_CHECK(begin_capture(cu_stream, 0 /* CU_STREAM_CAPTURE_MODE_GLOBAL */));
    enqueue_cuda_trace(trace, input, output, omit_first);
    CUDA_CHECK(end_capture(cu_stream, &trace->graph));
    check_graph_nodes(trace->graph, omit_first ? 2 : 3);
    CUDA_CHECK(instantiate(&trace->replay, trace->graph, 0));
}

static void close_cuda_trace(CudaTrace *trace) {
    if (trace->replay) CUDA_CHECK(trace->destroy_replay(trace->replay));
    if (trace->graph) CUDA_CHECK(trace->destroy_graph(trace->graph));
    int (*free_device)(CUdeviceptr) = cuda_symbol("cuMemFree_v2");
    int (*destroy_stream)(CUstream) = cuda_symbol("cuStreamDestroy_v2");
    int (*set_current)(CUcontext) = cuda_symbol("cuCtxSetCurrent");
    int (*release)(CUdevice) = cuda_symbol("cuDevicePrimaryCtxRelease_v2");
    CUDA_CHECK(free_device(trace->work));
    CUDA_CHECK(p_cuMemFreeHost(trace->mapped));
    for (size_t i = 0; i < 3; ++i) briev_dev_cuda_destroy_kernel(trace->kernels[i]);
    CUDA_CHECK(destroy_stream(cu_stream));
    cu_stream = NULL;
    CUDA_CHECK(set_current(NULL));
    CUDA_CHECK(release(cu_device));
    briev_dev_cuda_shutdown();
}
