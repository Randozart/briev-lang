# Follow a value across a C boundary

A C application wants to call a Briev function. Before writing any glue, decide which side supplies the function. A Briev `export` exposes a definition to a caller. A `frgn` declaration tells Briev about a function that another library supplies.

## Start with a value that crosses unchanged

Here is an excerpt from [boundary.bv](../examples/glue-host/boundary.bv). Build the complete file below so its declarations and imports travel together.

```text
import "glue/c.bv";

export defn identity(x: CDouble) -> CDouble {
    term x;
};
```

A C caller passes a double, for example 2.5. The exported definition accepts a `CDouble` and returns that same value. Use a known input to check that the host and guest agree on the calling convention before adding more logic.

## Inspect the interface

From the repository root, generate a library and the corresponding C declarations.

```sh
./target/release/brievc build examples/glue-host/boundary.bv --library --out target/learn/ffi
./target/release/brievc bindings examples/glue-host/boundary.bv c --out target/learn/ffi
```

Open the generated header and look up `identity`. Use the actual declaration when writing a caller. In particular, check for a state parameter in the generated interface and follow the initialization and teardown functions it exposes.

## Why strings need more care

Compare the bodies of `echo` and `greet` in the full file. The first returns the incoming `CStr`. The second explicitly converts the argument to a Briev `String` and converts the result back using `str_to_c`. A C string conventionally ends at a zero byte. A Briev string carries its byte length. An embedded zero can therefore change what the C caller sees.

## Exercise

Suppose a caller passes a temporary buffer to `echo` and frees it immediately. Can it safely read the returned pointer afterwards? No. The implementation returns the incoming value. The caller must keep the original storage alive while using it. For a function that allocates a fresh result, look up the matching release operation in its API before assuming who should free it.

[Host integration examples](../docs/guides/ffi-and-export.md) · [Foreign declarations and GLUE](../spec/SPEC.md#19-foreign-functions-export-and-glue)
