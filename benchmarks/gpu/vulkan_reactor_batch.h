// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

// Benchmark-only executor for a fixed three-dispatch reactor trace. These
// Vulkan objects and one shared projection are reused between measured calls.
#include <vulkan/vulkan.h>

#define VK_CHECK(call) do { VkResult result = (call); if (result != VK_SUCCESS) { \
    fprintf(stderr, "%s failed (%d)\n", #call, result); exit(2); } } while (0)

typedef struct {
    VkBuffer handle;
    VkDeviceMemory memory;
    VkMemoryPropertyFlags flags;
} Buffer;

typedef struct {
    VkInstance instance;
    VkDevice device;
    VkPhysicalDevice physical;
    uint32_t family;
    VkQueue queue;
    VkCommandPool commands;
    VkCommandBuffer command;
    VkFence fence;
    VkQueryPool query;
    VkPipelineLayout layout;
    VkDescriptorSetLayout set_layout;
    VkDescriptorPool descriptors;
    VkDescriptorSet set;
    VkPipeline pipeline[3];
    Buffer host, work;
    unsigned char *mapped;
    float timestamp_period;
    uint32_t timestamp_bits;
    uint64_t recordings, submissions;
} Vulkan;

static void device_uuid(const uint8_t *bytes, char uuid[37]) {
    int offset = 0;
    for (unsigned i = 0; i < VK_UUID_SIZE; ++i) {
        if (i == 4 || i == 6 || i == 8 || i == 10) uuid[offset++] = '-';
        snprintf(uuid + offset, 3, "%02x", bytes[i]);
        offset += 2;
    }
}

static int has_cooperative_matrix(VkPhysicalDevice physical) {
    uint32_t count = 0;
    VK_CHECK(vkEnumerateDeviceExtensionProperties(physical, NULL, &count, NULL));
    VkExtensionProperties *ext = calloc(count ? count : 1, sizeof(*ext));
    require(ext != NULL, "allocate device extensions");
    VK_CHECK(vkEnumerateDeviceExtensionProperties(physical, NULL, &count, ext));
    int present = 0;
    for (uint32_t i = 0; i < count; ++i) {
        present |= !strcmp(ext[i].extensionName, "VK_KHR_cooperative_matrix");
    }
    free(ext);
    return present;
}

static void select_device(Vulkan *vk, const char *wanted) {
    VkApplicationInfo app = { .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
        .pApplicationName = "Briev reactor batch experiment", .apiVersion = VK_API_VERSION_1_3 };
    VkInstanceCreateInfo info = { .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        .pApplicationInfo = &app };
    VK_CHECK(vkCreateInstance(&info, NULL, &vk->instance));
    uint32_t count = 0;
    VK_CHECK(vkEnumeratePhysicalDevices(vk->instance, &count, NULL));
    require(count > 0, "no Vulkan device found");
    VkPhysicalDevice *devices = calloc(count, sizeof(*devices));
    require(devices != NULL, "allocate device list");
    VK_CHECK(vkEnumeratePhysicalDevices(vk->instance, &count, devices));
    for (uint32_t i = 0; i < count; ++i) {
        VkPhysicalDeviceIDProperties id = { .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES };
        VkPhysicalDeviceSubgroupProperties subgroup = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES, .pNext = &id };
        VkPhysicalDeviceProperties2 properties = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2, .pNext = &subgroup };
        VkPhysicalDeviceShaderFloat16Int8Features fp16 = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES };
        VkPhysicalDeviceFeatures2 features = {
            .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2, .pNext = &fp16 };
        vkGetPhysicalDeviceProperties2(devices[i], &properties);
        vkGetPhysicalDeviceFeatures2(devices[i], &features);
        VkPhysicalDeviceProperties p = properties.properties;
        char uuid[37];
        device_uuid(id.deviceUUID, uuid);
        if (!wanted || strcmp(wanted, uuid) == 0) {
            printf("# device=%s vendor=%04x id=%04x api=%u.%u.%u driver_raw=%u type=%u uuid=%s int64=%u fp64=%u fp16=%u subgroup=%u coopmat=%d\n",
                p.deviceName, p.vendorID, p.deviceID, VK_API_VERSION_MAJOR(p.apiVersion),
                VK_API_VERSION_MINOR(p.apiVersion), VK_API_VERSION_PATCH(p.apiVersion),
                p.driverVersion, p.deviceType, uuid, features.features.shaderInt64,
                features.features.shaderFloat64, fp16.shaderFloat16, subgroup.subgroupSize,
                has_cooperative_matrix(devices[i]));
        }
        if (!wanted || strcmp(wanted, uuid) != 0) continue;
        require(p.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU, "selected Vulkan device is a CPU");
        require(p.apiVersion >= VK_API_VERSION_1_3 && features.features.shaderInt64,
            "fixture needs Vulkan 1.3 and shaderInt64");
        require(p.limits.maxComputeWorkGroupInvocations >= 256 &&
            p.limits.maxComputeWorkGroupSize[0] >= 256, "fixture needs 256 invocations per group");
        vk->physical = devices[i];
        vk->timestamp_period = p.limits.timestampPeriod;
    }
    free(devices);
    require(!wanted || vk->physical != VK_NULL_HANDLE, "Vulkan UUID not found");
}

static void create_device(Vulkan *vk) {
    uint32_t count = 0;
    vkGetPhysicalDeviceQueueFamilyProperties(vk->physical, &count, NULL);
    VkQueueFamilyProperties *families = calloc(count ? count : 1, sizeof(*families));
    require(families != NULL, "allocate queue families");
    vkGetPhysicalDeviceQueueFamilyProperties(vk->physical, &count, families);
    uint32_t index = 0;
    while (index < count && !(families[index].queueFlags & VK_QUEUE_COMPUTE_BIT)) ++index;
    require(index < count, "no Vulkan compute queue");
    vk->family = index;
    vk->timestamp_bits = families[index].timestampValidBits;
    free(families);
    float priority = 1;
    VkDeviceQueueCreateInfo queue = { .sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
        .queueFamilyIndex = index, .queueCount = 1, .pQueuePriorities = &priority };
    VkPhysicalDeviceFeatures enables = { .shaderInt64 = VK_TRUE };
    VkDeviceCreateInfo info = { .sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
        .queueCreateInfoCount = 1, .pQueueCreateInfos = &queue, .pEnabledFeatures = &enables };
    VK_CHECK(vkCreateDevice(vk->physical, &info, NULL, &vk->device));
    vkGetDeviceQueue(vk->device, index, 0, &vk->queue);
}

static uint32_t memory_type(const VkPhysicalDeviceMemoryProperties *props, uint32_t bits,
                            VkMemoryPropertyFlags flags) {
    for (uint32_t i = 0; i < props->memoryTypeCount; ++i) {
        if ((bits & (1u << i)) && (props->memoryTypes[i].propertyFlags & flags) == flags) return i;
    }
    return props->memoryTypeCount;
}

static Buffer create_buffer(Vulkan *vk, VkMemoryPropertyFlags flags) {
    Buffer buffer;
    VkBufferCreateInfo desc = { .sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
        .size = descs[0].program_bytes, .usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT |
            VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT };
    VK_CHECK(vkCreateBuffer(vk->device, &desc, NULL, &buffer.handle));
    VkMemoryRequirements req;
    VkPhysicalDeviceMemoryProperties props;
    vkGetBufferMemoryRequirements(vk->device, buffer.handle, &req);
    vkGetPhysicalDeviceMemoryProperties(vk->physical, &props);
    uint32_t type = props.memoryTypeCount;
    if ((flags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) && !getenv("BRIEV_BATCH_COHERENT_FIRST")) {
        type = memory_type(&props, req.memoryTypeBits, flags | VK_MEMORY_PROPERTY_HOST_CACHED_BIT);
    }
    if (type == props.memoryTypeCount) type = memory_type(&props, req.memoryTypeBits, flags);
    require(type < props.memoryTypeCount, "no suitable Vulkan memory type");
    buffer.flags = props.memoryTypes[type].propertyFlags;
    printf("# memory_flags=0x%x requested=0x%x\n", buffer.flags, flags);
    VkMemoryAllocateInfo alloc = { .sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
        .allocationSize = req.size, .memoryTypeIndex = type };
    VK_CHECK(vkAllocateMemory(vk->device, &alloc, NULL, &buffer.memory));
    VK_CHECK(vkBindBufferMemory(vk->device, buffer.handle, buffer.memory, 0));
    return buffer;
}

static void create_pipeline(Vulkan *vk, size_t index) {
    char name[128];
    snprintf(name, sizeof(name), "reactor_batch_%s.spv.trim", descs[index].txn_name);
    FILE *file = fopen(name, "rb");
    require(file && fseek(file, 0, SEEK_END) == 0, name);
    long len = ftell(file);
    require(len > 0 && len % 4 == 0 && fseek(file, 0, SEEK_SET) == 0, "invalid SPIR-V size");
    uint32_t *code = malloc((size_t)len);
    require(code && fread(code, 1, (size_t)len, file) == (size_t)len, "read shader");
    fclose(file);
    VkShaderModuleCreateInfo shader = { .sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
        .codeSize = (size_t)len, .pCode = code };
    VkShaderModule module;
    VK_CHECK(vkCreateShaderModule(vk->device, &shader, NULL, &module));
    free(code);
    VkComputePipelineCreateInfo info = { .sType = VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        .layout = vk->layout, .stage = { .sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            .stage = VK_SHADER_STAGE_COMPUTE_BIT, .module = module, .pName = "main" } };
    VK_CHECK(vkCreateComputePipelines(vk->device, VK_NULL_HANDLE, 1, &info, NULL, &vk->pipeline[index]));
    vkDestroyShaderModule(vk->device, module, NULL);
}

static void setup_vulkan(Vulkan *vk, const char *uuid) {
    select_device(vk, uuid);
    create_device(vk);
    vk->host = create_buffer(vk, VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT);
    vk->work = create_buffer(vk, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT);
    void *mapped = NULL;
    VK_CHECK(vkMapMemory(vk->device, vk->host.memory, 0, VK_WHOLE_SIZE, 0, &mapped));
    vk->mapped = mapped;
    VkDescriptorSetLayoutBinding binding = { .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
        .descriptorCount = 1, .stageFlags = VK_SHADER_STAGE_COMPUTE_BIT };
    VkDescriptorSetLayoutCreateInfo set = { .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
        .bindingCount = 1, .pBindings = &binding };
    VK_CHECK(vkCreateDescriptorSetLayout(vk->device, &set, NULL, &vk->set_layout));
    VkPipelineLayoutCreateInfo layout = { .sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
        .setLayoutCount = 1, .pSetLayouts = &vk->set_layout };
    VK_CHECK(vkCreatePipelineLayout(vk->device, &layout, NULL, &vk->layout));
    VkDescriptorPoolSize size = { VK_DESCRIPTOR_TYPE_STORAGE_BUFFER, 1 };
    VkDescriptorPoolCreateInfo pool = { .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
        .maxSets = 1, .poolSizeCount = 1, .pPoolSizes = &size };
    VK_CHECK(vkCreateDescriptorPool(vk->device, &pool, NULL, &vk->descriptors));
    VkDescriptorSetAllocateInfo alloc = { .sType = VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
        .descriptorPool = vk->descriptors, .descriptorSetCount = 1, .pSetLayouts = &vk->set_layout };
    VK_CHECK(vkAllocateDescriptorSets(vk->device, &alloc, &vk->set));
    VkDescriptorBufferInfo buffer = { .buffer = vk->work.handle, .range = descs[0].program_bytes };
    VkWriteDescriptorSet write = { .sType = VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
        .dstSet = vk->set, .descriptorCount = 1, .descriptorType = VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
        .pBufferInfo = &buffer };
    vkUpdateDescriptorSets(vk->device, 1, &write, 0, NULL);
    for (size_t i = 0; i < 3; ++i) create_pipeline(vk, i);
    VkCommandPoolCreateInfo command_pool = { .sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        .flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT, .queueFamilyIndex = vk->family };
    VK_CHECK(vkCreateCommandPool(vk->device, &command_pool, NULL, &vk->commands));
    VkCommandBufferAllocateInfo commands = { .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
        .commandPool = vk->commands, .level = VK_COMMAND_BUFFER_LEVEL_PRIMARY, .commandBufferCount = 1 };
    VK_CHECK(vkAllocateCommandBuffers(vk->device, &commands, &vk->command));
    VkFenceCreateInfo fence = { .sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO };
    VK_CHECK(vkCreateFence(vk->device, &fence, NULL, &vk->fence));
    if (vk->timestamp_bits && getenv("BRIEV_REACTOR_TIMESTAMPS")) {
        VkQueryPoolCreateInfo query = { .sType = VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
            .queryType = VK_QUERY_TYPE_TIMESTAMP, .queryCount = 6 };
        VK_CHECK(vkCreateQueryPool(vk->device, &query, NULL, &vk->query));
    }
}

static void close_vulkan(Vulkan *vk) {
    if (vk->query) vkDestroyQueryPool(vk->device, vk->query, NULL);
    vkDestroyFence(vk->device, vk->fence, NULL);
    vkDestroyCommandPool(vk->device, vk->commands, NULL);
    vkDestroyDescriptorPool(vk->device, vk->descriptors, NULL);
    for (size_t i = 0; i < 3; ++i) vkDestroyPipeline(vk->device, vk->pipeline[i], NULL);
    vkDestroyPipelineLayout(vk->device, vk->layout, NULL);
    vkDestroyDescriptorSetLayout(vk->device, vk->set_layout, NULL);
    vkUnmapMemory(vk->device, vk->host.memory);
    vkDestroyBuffer(vk->device, vk->host.handle, NULL);
    vkDestroyBuffer(vk->device, vk->work.handle, NULL);
    vkFreeMemory(vk->device, vk->host.memory, NULL);
    vkFreeMemory(vk->device, vk->work.memory, NULL);
    vkDestroyDevice(vk->device, NULL);
    vkDestroyInstance(vk->instance, NULL);
}

static void barrier(Vulkan *vk, VkPipelineStageFlags src_stage, VkAccessFlags src,
                    VkPipelineStageFlags dst_stage, VkAccessFlags dst) {
    VkMemoryBarrier dependency = { .sType = VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        .srcAccessMask = src, .dstAccessMask = dst };
    vkCmdPipelineBarrier(vk->command, src_stage, dst_stage, 0, 1, &dependency, 0, NULL, 0, NULL);
}

static void copy_field(Vulkan *vk, const BrievField *field, int upload) {
    VkBufferCopy area = { field->proj_offset, field->proj_offset, field->count * field->elem_bytes };
    vkCmdCopyBuffer(vk->command, upload ? vk->host.handle : vk->work.handle,
        upload ? vk->work.handle : vk->host.handle, 1, &area);
}

static void begin(Vulkan *vk, VkCommandBufferUsageFlags flags) {
    VK_CHECK(vkResetCommandBuffer(vk->command, 0));
    VkCommandBufferBeginInfo begin = { .sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        .flags = flags };
    VK_CHECK(vkBeginCommandBuffer(vk->command, &begin));
    ++vk->recordings;
}

static void submit(Vulkan *vk) {
    VK_CHECK(vkResetFences(vk->device, 1, &vk->fence));
    VkSubmitInfo info = { .sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
        .commandBufferCount = 1, .pCommandBuffers = &vk->command };
    VK_CHECK(vkQueueSubmit(vk->queue, 1, &info, vk->fence));
    ++vk->submissions;
    VK_CHECK(vkWaitForFences(vk->device, 1, &vk->fence, VK_TRUE, 30000000000ULL));
}

static void dispatch(Vulkan *vk, uint32_t node, uint32_t n, int omit) {
    if (vk->query) {
        vkCmdResetQueryPool(vk->command, vk->query, node * 2, 2);
        vkCmdWriteTimestamp(vk->command, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT, vk->query, node * 2);
    }
    vkCmdBindPipeline(vk->command, VK_PIPELINE_BIND_POINT_COMPUTE, vk->pipeline[node]);
    vkCmdBindDescriptorSets(vk->command, VK_PIPELINE_BIND_POINT_COMPUTE,
        vk->layout, 0, 1, &vk->set, 0, NULL);
    if (!omit) vkCmdDispatch(vk->command, (n + 255) / 256, 1, 1);
    if (vk->query) vkCmdWriteTimestamp(vk->command, VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT,
        vk->query, node * 2 + 1);
}

static void record_node(Vulkan *vk, const BrievField *input, const BrievField *output,
                        uint32_t node, int negative) {
    if (node == 0) {
        if (negative) {
            vkCmdFillBuffer(vk->command, vk->work.handle, 0, VK_WHOLE_SIZE, 0);
            barrier(vk, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT);
        }
        copy_field(vk, input, 1);
        barrier(vk, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT,
            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_ACCESS_SHADER_READ_BIT);
    } else {
        barrier(vk, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_ACCESS_SHADER_WRITE_BIT,
            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_ACCESS_SHADER_READ_BIT);
    }
    dispatch(vk, node, (uint32_t)input->count, negative && node == 0);
    if (!output) return;
    barrier(vk, VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT, VK_ACCESS_SHADER_WRITE_BIT,
        VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_READ_BIT);
    copy_field(vk, output, 0);
    barrier(vk, VK_PIPELINE_STAGE_TRANSFER_BIT, VK_ACCESS_TRANSFER_WRITE_BIT,
        VK_PIPELINE_STAGE_HOST_BIT, VK_ACCESS_HOST_READ_BIT);
}

static void record_vulkan_batch(Vulkan *vk, const BrievField *input, const BrievField *output,
                                VkCommandBufferUsageFlags flags, int negative) {
    begin(vk, flags);
    for (uint32_t node = 0; node < 3; ++node) {
        record_node(vk, input, node == 2 ? output : NULL, node, negative);
    }
    VK_CHECK(vkEndCommandBuffer(vk->command));
}

static void run_vulkan(Vulkan *vk, const BrievField *input, const BrievField *outputs[3],
                       int eager, int batch) {
    if (batch) {
        record_vulkan_batch(vk, input, outputs[2], VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT, 0);
        submit(vk);
        return;
    }
    for (uint32_t node = 0; node < 3; ++node) {
        begin(vk, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT);
        record_node(vk, input, eager || node == 2 ? outputs[node] : NULL, node, 0);
        VK_CHECK(vkEndCommandBuffer(vk->command));
        submit(vk);
    }
}

static double vulkan_gpu_time(Vulkan *vk) {
    if (!vk->query) return -1;
    uint64_t time[6];
    VK_CHECK(vkGetQueryPoolResults(vk->device, vk->query, 0, 6, sizeof(time), time,
        sizeof(time[0]), VK_QUERY_RESULT_64_BIT | VK_QUERY_RESULT_WAIT_BIT));
    uint64_t mask = vk->timestamp_bits == 64 ? UINT64_MAX : (1ULL << vk->timestamp_bits) - 1;
    // Device span from first dispatch marker to last, including GPU idle gaps.
    return (double)((time[5] - time[0]) & mask) * vk->timestamp_period;
}
