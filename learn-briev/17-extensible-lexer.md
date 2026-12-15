# Parse a manifest without losing errors

A scanner sends short tokens. `P2` means two pallets and `L3` means three loose crates. The operator wants a total and a count of unreadable entries. Silently treating every unfamiliar token as zero would hide a damaged label.

## Separate spelling from value

```briev
println!(12);
println!(0x0C);
```

Both lines print 12. The compiler recognizes hexadecimal notation and the decimal spelling as the same integer. In contrast, the scanner supplies text while the program runs. Briev currently exposes no custom literal prefix or suffix bindings. We can make our accepted vocabulary explicit in an ordinary function.

## Build a small decoder

```briev
enum Scan {
    Valid(Int),
    Invalid(String),
};

defn decode(token: String) -> Scan {
    term match token {
        "P2" => Valid(2 * 12),
        "L3" => Valid(3),
        "L0" => Valid(0),
        _ => Invalid(token),
    };
};

node entry [beginprogram][true] {
    let labels: List<String> = ["P2", "L0", "?", "L3"];
    let crates: Int = 0;
    let errors: Int = 0;
    seq foreach label in labels {
        match decode(label) {
            Valid(n) => { crates = crates + n; },
            Invalid(bad) => { errors = errors + 1; },
        };
    };
    println!("Crates {} | Errors {}", crates, errors);
    endprogram 0;
};
```

## Trace the two accumulators

| Token | Result | Crates so far | Errors so far |
| --- | --- | --- | --- |
| P2 | Valid(24) | 24 | 0 |
| L0 | Valid(0) | 24 | 0 |
| ? | Invalid("?") | 24 | 1 |
| L3 | Valid(3) | 27 | 1 |

The difference between the middle rows is the reason for the enum. A zero shipment is still a successful scan. Replacing `?` with `L0` should change only the error count.

## Finish the dock project

Add `B1` for a bundle of six. Put it at the end of the original list. Expect 33 crates and one error. Check `P20` too. The current decoder recognizes exactly the listed strings, so `P20` must fail. Supporting arbitrary counts is a separate change requiring digit validation and a policy for oversized inputs.

Finally, use the capacity rule from [the reactor](03-reactive.md) to decide whether to accept the manifest. Try a dock with 30 spaces. The original 27 crates fit, but the damaged scan means the total is incomplete. Require both a complete manifest and enough space. Test the cases of a clean exact fit, a clean overflow and a damaged manifest with room to spare.

[Literal forms](../spec/SPEC.md#16-literals-ranges-and-slicing) · [Regression tests](10-best-practices.md)
