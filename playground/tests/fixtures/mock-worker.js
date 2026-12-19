import {
  STATUS,
  createResultMessage,
  validateRunMessage,
} from "../../protocol.js";

function resultFor(source, format) {
  if (source.includes("STATUS:fuel_exhausted")) {
    return { status: STATUS.FUEL_EXHAUSTED, stdout: "", diagnostics: [] };
  }
  if (source.includes("STATUS:output_truncated")) {
    return {
      status: STATUS.OUTPUT_TRUNCATED,
      stdout: "truncated-prefix",
      diagnostics: [],
      notice: "Output was truncated at the test limit.",
    };
  }
  if (source.includes("STATUS:memory_limit")) {
    return { status: STATUS.MEMORY_LIMIT, stdout: "", diagnostics: [] };
  }
  if (source.includes("STATUS:invalid_utf8")) {
    return {
      status: STATUS.INVALID_UTF8,
      stdout: "ok\ufffd",
      diagnostics: [],
      notice: "Output contained invalid UTF-8; invalid bytes are shown as \ufffd.",
    };
  }
  if (source.includes("STATUS:denied")) {
    return {
      status: STATUS.DENIED,
      stdout: "",
      diagnostics: [{ severity: "error", message: "denied by test sandbox", line: 2, column: 5 }],
    };
  }
  const literalAt = source.indexOf("LITERAL:");
  if (literalAt !== -1) {
    return {
      status: STATUS.COMPLETED,
      stdout: source.slice(literalAt + "LITERAL:".length),
      diagnostics: [],
    };
  }
  if (source.includes("println!();")) {
    return { status: STATUS.COMPLETED, stdout: "\n", diagnostics: [] };
  }
  if (source.includes('println!("first")')) {
    return { status: STATUS.COMPLETED, stdout: "first\n", diagnostics: [] };
  }
  if (source.includes('println!("second")')) {
    return { status: STATUS.COMPLETED, stdout: "second\n", diagnostics: [] };
  }
  return {
    status: STATUS.COMPLETED,
    stdout: `mock:${format}:${source}\n`,
    diagnostics: [],
  };
}

self.addEventListener("message", (event) => {
  const data = event.data;
  const fallbackRequestId = data && typeof data.requestId === "string" && data.requestId.length > 0
    ? data.requestId
    : "invalid";
  const validation = validateRunMessage(data);
  if (!validation.ok) {
    self.postMessage(createResultMessage({
      requestId: fallbackRequestId,
      result: {
        status: validation.status ?? STATUS.INVALID_REQUEST,
        stdout: "",
        diagnostics: [{ severity: "error", message: validation.message }],
      },
    }));
    return;
  }

  const { requestId, source, format } = validation.value;
  if (source.includes("HANG")) return;
  self.postMessage(createResultMessage({ requestId, result: resultFor(source, format) }));
});
