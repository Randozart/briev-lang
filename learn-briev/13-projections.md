# Measure a label in bytes, characters and entries

A crate printer has a six-byte field. Can it store `café`? What about `東京`? Predict both answers before running the example.

```briev
let label: String = "café";
println!(label::Length);
println!(CharCount#(label));
let ports: List<String> = ["café", "東京"];
println!(ports.Count#());
```

The three results are 5, 4 and 2. Each answers a different question.

| Expression | Question | Calculation |
| --- | --- | --- |
| `label::Length` | How many bytes are stored? | 1 + 1 + 1 + 2 |
| `CharCount#(label)` | How many Unicode scalar values? | c, a, f, é |
| `ports.Count#()` | How many entries in the list? | Two labels |

## Follow the bytes

In UTF-8 the bytes for this spelling of `café` are `63 61 66 C3 A9` in hexadecimal. The last two together encode é. Cutting the first four bytes would leave an incomplete character. If the printer allows four bytes, either reject the label or shorten it at a valid boundary. For this label the longest complete prefix that fits is `caf`.

`::Length` reads stored information from the string's frame. `CharCount#` asks for a computation over the encoded text. A visual glyph can itself consist of several scalar values, for example an e followed by a combining accent. A count of scalars alone cannot tell you the width on a printed label.

## Check the boundary

Change `label` to `"東京"`. Each character needs three bytes. Six bytes fit exactly if all six are available for text. Add an ASCII exclamation mark and the result becomes seven. For a device that reserves one byte for a terminator, how much payload fits? Five bytes. The original café fits and 東京 exceeds the limit.

[Frame accessors](../spec/SPEC.md#17-frame-accessors) · [Strings and slices](06-string.md)
