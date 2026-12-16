# Strings, slices, and a tiny command parser

A dock operator types `+lights` to enable the lights or `-fan` to disable a fan. Each command has a one-byte sign followed by a name. Start by cutting a known input into those two parts.

```briev
let line: String = "+lights";
println!(line::Length);
println!(line[:1]);
println!(line[1:]);
```

This prints 7, then `+`, then `lights`. A slice includes the starting position and stops before the end position. In `[:1]` the missing start means zero. In `[1:]` the missing end means the end of the string.

## Handle incomplete commands

```briev
defn describe(line: String) -> String {
    when line::Length < 2 {
        term "Expected +name or -name";
    };
    term match line[:1] {
        "+" => "Enable " + line[1:],
        "-" => "Disable " + line[1:],
        _   => "Unknown command",
    };
};

println!(describe("+lights"));
println!(describe("-fan"));
println!(describe("+"));
println!(describe("?fan"));
```

The early return handles an empty input or a single sign before the slice. The two literal arms recognize a prefix. The underscore catches any other first byte. Each arm produces a string, so the caller can decide where to print it.

| Input | Result | Reason |
| --- | --- | --- |
| `+lights` | Enable lights | First arm |
| `-fan` | Disable fan | Second arm |
| `+` | Expected +name or -name | Missing name |
| `?fan` | Unknown command | Default arm |

## Exercise

Make the bare command `?` return `Help`. Where should you put that check? Place `when line == "?" { term "Help"; };` before the length guard. Putting it after the guard would make it unreachable for a one-byte input.

The grammar assumes an ASCII sign. UTF-8 characters in the name can use several bytes. Keep the name intact or use character-aware operations when you want to split it further. The [accessor lesson](13-projections.md) measures the difference.

[Complete command example with tests](../examples/readme/command.bv) · [String companion](examples/ch06_string.bv)

## Build a message incrementally

Use the string builder when the number of pieces depends on input. Its
buffer grows geometrically so an append can usually reuse the current
allocation. Call `into_string` once when the message is complete. It
copies the accumulated bytes into the result and releases the builder.

```briev
import { StringBuilder, new_builder, append_str_in_place, into_string } from "std/string_builder.bv";

let message: StringBuilder = new_builder();
foreach i in 0..512 {
    message = append_str_in_place(message, "a");
};
let result: String = into_string(message);
println!(result::Length);
```

For a single integer byte value, `int_to_char(value & 255)` selects the Unicode
scalar from U+0000 through U+00FF. A sequence of UTF-8 bytes needs to be
decoded as a sequence, since one scalar may span several bytes.

## Show progress while a program runs

The native standard library buffers stdout. If a long-running program
prints progress to a pipe or file, call `log_flush_stdout()` after the
line you want readers to see.

```briev
import "std/io/logging.bv";
println!("Loading data");
log_flush_stdout();
```
