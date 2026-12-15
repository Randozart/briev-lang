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

## What makes a line executable?

`println!` is a macro. The exclamation mark tells Briev to expand the call during compilation. The resulting program writes the text when it runs. The parentheses contain the input, the quotes delimit a string, and the semicolon ends the statement.

A native script can start with executable statements at file scope. The compiler supplies a one-shot entry that executes them in order.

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

## Compiler setup and compatibility

Use the [build instructions](../README.md#try-it) for the native compiler. These one-line scripts require support for file-scope macro statements. An older build may report `unknown top-level item 'println'`. You can run the same call inside an explicit entry on those builds.

```briev
node entry [beginprogram][true] {
    println!("Hello from Briev");
    endprogram 0;
};
```

The next lesson explains why you might want to write an entry or a node yourself.
