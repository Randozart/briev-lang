# Run the same rule with two source profiles

A dock operator enters `+lights` to switch on the lights. We will accept a plus followed by a name and reject an empty request. First put this in `switch.bv`.

```briev
defn describe(line: String) -> String {
    when line::Length < 2 {
        term "Missing command or name";
    };
    term match line[:1] {
        "+" => "Enable " + line[1:],
        _ => "Unknown command",
    };
};

node main [beginprogram][true] {
    println!(describe("+lights"));
    println!(describe("+"));
    endprogram 0;
};
```

## Let indentation mark the blocks

Save this second version as `switch.f.bv`. Keep the indentation, including the extra level under `when`.

```text
defn describe(line: String) -> String
    when line::Length < 2
        term "Missing command or name"
    term match line[:1]
        "+" => "Enable " + line[1:]
        _ => "Unknown command"

node main [beginprogram][true]
    println!(describe("+lights"))
    println!(describe("+"))
    endprogram 0
```

```sh
./target/release/brievc build switch.bv --out target/learn/braces
./target/release/brievc build switch.f.bv --out target/learn/indent
```

Run the executable reported by each build. Both should print `Enable lights` followed by `Missing command or name`. Find the closing brace of the short-input check in the first version. In the second, the return to the indentation of `when` ends that block. If the match stayed inside it, a valid input would skip the match entirely.

## Choose a profile for a new job

The last extension selects the language family. Both files end in `.bv`. The extra `.f` selects indentation syntax. A different modifier, `.s`, requests stricter verification. A button connected to a rendered transaction belongs in `.rbv`. A compute shader belongs in `.abv`. Changing an extension alone cannot supply the missing view or kernel.

Run `./target/release/brievc targets` to inspect available targets. A project's `folio.toml` and the compiler's `--target` option can select a target. Check the [profile table](../spec/SPEC.md#3-source-files-and-target-profiles) before combining modifiers.

## Exercise

Support `-lights` in both files. Insert a minus arm returning `"Disable " + line[1:]` before the wildcard. Try `-`, `-fan` and `?fan`. The first stops at the length check, the second takes your new arm and the third reaches the wildcard. Compare with the [command example](../examples/readme/command.f.bv).
