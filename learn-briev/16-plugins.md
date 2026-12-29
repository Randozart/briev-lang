# Trace a macro from source to output

A dock receipt needs a heading, one blank line and a total. Before running this program, write down the precise order of the characters you expect to see.

```briev
defn price(crates: Int) -> Int {
    term crates * 3;
};

println!("East dock");
println!();
println!("{} crates cost {} credits", 4, price(4));
```

```text
East dock

4 crates cost 12 credits
```

## Separate expansion from execution

While compiling, Briev recognizes the exclamation mark and expands the print macro. The empty invocation requests a newline. In the last call the first pair of braces corresponds to 4. The second corresponds to the result of `price(4)`. The resulting executable can print the receipt every time you run it.

Swap the two arguments and rebuild. The program can still print a perfectly formatted sentence saying four credits bought twelve crates. Both arguments are integers. A compiler cannot deduce which business meaning you intended from their types. A golden output test can catch the swap.

## Find the stage responsible

Run the executable twice, edit the heading in the source and run the existing executable again. The old heading remains. Rebuilding is the step that incorporates the edited text. Now remove the closing parenthesis from a scratch copy. Parsing fails before a new executable can run. Check the build status before trusting output from a previous build.

A compiler plugin can transform the program during compilation. The print expansion and the script machinery do separate jobs. One turns a macro call into output operations. The other gives file-scope statements a place to run.

## Choose a guarantee

Try adding these blocks to the receipt program.

```briev
$(Checked) { EmitInfo$("receipt checked"); };
$(Produced) { EmitInfo$("receipt built"); };
```

Ordinary `check` prints only the first message. A successful build also
prints the second, even when you request just LLVM IR. A type error prevents
both. Running the resulting executable repeats neither message.

The [seven milestones](../spec/SPEC.md#183-stages) are Source, Parsed,
Resolved, Typed, Checked, Realized and Produced. Source needs an external
registration because an inline block is discovered during parsing. The last
three currently accept diagnostics with a single string literal. See the
[plugin guide](../docs/architecture/features/plugins.md#pipeline-stages)
for priorities and migration from retired pass names. Typed is the last point for program edits.

## What exists only at build time?

The specification uses this declaration as an example of a compile-time binding.

```text
$const Limit = 32;
```

The binding is erased before runtime. A reading supplied by a sensor after startup cannot determine this constant. Keep such readings in runtime state. If a build-time macro reads a file, changing that file can change a future build even when the program source stays identical.

Use `brievc audit` to investigate required capabilities and `--emit-beast` to examine compiler snapshots. Record any build inputs alongside the command so another person can reproduce the expansion.

[Compile-time execution](../spec/SPEC.md#18-compile-time-execution-and-macros) · [Macro guide](../docs/learn/macros.md)
