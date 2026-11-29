# Writing the Briev compiler in Briev

The published native `brievc` 1.0.0 is our bootstrap compiler. It gives us a fixed executable that can build and run new compiler code written in Briev. Rust still drives the released compiler.

## What runs today

At the 1.0.0 tag, four of the twelve top-level Briev modules in this directory pass `brievc check`: `reader.bv`, `token.bv`, `needs_state.bv` and `soa_reorder.bv`. The other eight include the historical lexer, parser, proof engine and driver. They remain useful design material. The backend directory was outside this check.

The first new frontend piece is [word_scan.bv](word_scan.bv). Given source text and a starting byte offset, `word_end` returns the exclusive end of a possible identifier. In `Sqrt#(` it returns 5 from offset 0. In `12` it returns 0 from offset 0. Keyword and punctuation dispatch will use the complete spelling to decide the token kind.

Run its native [fixture](../../tests/tier1/selfhost_word_scan.bv) from the repository root with the published compiler on your path. The working tree supplies the new Briev module.

```sh
BRIEV_HOME="$PWD" brievc test tests/tier1/selfhost_word_scan.bv
```

## The bootstrap milestone

First, make the Briev lexer emit token kinds and byte spans, and compare them with the Rust lexer on compiler sources and malformed input. The parser can then consume that same stream. Follow the parser with semantic analysis, diagnostics and native code generation, using the released compiler as a reference at each step.

The decisive test comes when the Briev-built compiler can compile its own source. Run that second compiler on the same source, compare its output, and run the language conformance corpus through both generations.
