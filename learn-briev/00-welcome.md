# Your first Briev script

**Compiler version** · File-scope print macros need the updated compiler. If your build rejects the first line, use the explicit entry at the end of this lesson.

Save this entire program as `hello.bv`.

```briev
println!("Hello from Briev");
```

From the compiler checkout, build the script and run the executable.

```sh
./target/release/brievc build hello.bv --out target/learn
./target/learn/hello
```

You should see `Hello from Briev` on its own line. The first command turns the source file into a program. The second runs that program. If you change the text and run only the second command, you will still see the old greeting.

When the Learn Briev documentation host serves the playground assets, the same example can run inside the page:

```html
<briev-playground format="bv">
  <pre><code>println!("Hello from Briev");</code></pre>
</briev-playground>
```

Without JavaScript the code remains readable. The browser sandbox supports the same greeting and other one-shot examples under explicit resource limits; see the [playground contract](../playground/README.md) for the supported subset and security boundary.

## What makes a line executable?

`println!` is a macro. The exclamation mark tells Briev to expand the call during compilation. The resulting program writes the text when it runs. The parentheses contain the input, the quotes delimit a string, and the semicolon ends the statement.

A native script can start with executable statements at file scope. The compiler supplies a one-shot entry that executes them in order.

## Try the same greeting without a semicolon

Save this one line as `hello.f.bv`. The extra `.f` selects formatted source.

```text
println!("Hello World")
```

```sh
./target/release/brievc build hello.f.bv --out target/learn
./target/learn/hello.f
```

You should see `Hello World`. Now save the same line in `hello.bv`. Predict what will happen when you rebuild it. Ordinary `.bv` expects a semicolon at the end of the statement. Add it and both programs print the same greeting. In `.f.bv` a semicolon is an error. For larger programs, indentation marks the blocks. [Compare both styles in a command parser](12-pragmas.md).

## Where did the imports and entry point come from?

Look at the one-line file again. It contains no imports and declares no node. Three compiler plugins help explain why it works.

- **`prelude-native`** supplies the prelude, a set of standard library imports that includes `std/io.bv`. The compiler runs this ordinary plugin at compile time, before type checking. You can read its Briev source in `plugins/parsed/prelude-native.bv`.
- **`print`** expands the `println!` macro into operations that write the greeting and a newline when the program runs.
- **`script`** gives the file-scope statement a one-shot entry called `script_main`.

Both filenames select the same native plugins. The `.f` changes how the compiler reads the punctuation and indentation. The script plugin is what lets you omit an explicit entry in either spelling.

## See what the compiler added

Build the formatted version again with snapshots enabled.

```sh
./target/release/brievc build hello.f.bv --emit-beast --out target/learn
```

Open `hello.f.parse.999.beast` and `hello.f.parse.000.beast` beside your source file. Search both for `std/io.bv` and `script_main`. In this example both names appear in the second snapshot. One is an import supplied by the prelude and the other is the entry that runs your code.

## Predict the line breaks

Replace the entire file with this version. Count the lines before rebuilding.

```briev
print!("Dock ");
println!(7);
println!();
println!("Ready");
```

```text
Dock 7

Ready
```

`print!` leaves the cursor on the same line. `println!(7);` writes the number followed by a newline. With empty parentheses, `println!();` writes just a newline. That is where the blank line comes from.

## Put a value in a sentence

```briev
let crates: Int = 3;
println!("Loaded {} crates", crates);
```

The braces mark the position of the argument after the string. Change `3` to `12` and rebuild. To print a second value, add another `{}` and a second argument in the same order.

With a format string, Briev evaluates the arguments from left to right
before printing the sentence. A numbered placeholder such as `{0}` can
reuse the first argument. Try the [nested output example](../examples/formatted-print-order.bv)
and predict which text appears first.

## Mark the start of a script

Put module declarations above `beginprogram;`. Below it, you can start
with a local `let`, an assignment, or another executable statement.
In `.f.bv`, put `beginprogram` on its own line. [Run the script boundary example](../examples/explicit-script-boundary.bv).

## Compiler setup and compatibility

Use the [build instructions](../README.md#try-it) for the native compiler. These one-line scripts require support for file-scope macro statements. An older build may report `unknown top-level item 'println'`. You can run the same call inside an explicit entry on those builds.

```briev
node entry [beginprogram][true] {
    println!("Hello from Briev");
    endprogram 0;
};
```

The next lesson explains why you might want to write an entry or a node yourself.
