# Turn an example into a regression test

Suppose the dock accepts a negative crate count by mistake. You could check this by hand after every edit. A small test can keep the rule beside the implementation.

## Define the boundary

Save this file as `capacity.bv`.

```briev
defn fits(crates: Int) -> Bool {
    term crates >= 0 && crates <= 3;
};

test bay_capacity {
    expect fits(0);
    expect fits(3);
    expect !fits(4);
    expect !fits(-1);
};

println!(fits(2));
```

Run `./target/release/brievc test capacity.bv`. Each `expect` must evaluate to true. A normal build runs the script and prints the result of `fits(2)`. The test block is a separate way to exercise the function.

## Make the test fail deliberately

Replace `crates <= 3` with `crates < 3`. Of the four expectations, only `fits(3)` changes its result. Run the test command again. Restore the inclusive comparison and rerun it. A useful test catches that one-character change.

## Test a whole program

```sh
./target/release/brievc test learn-briev/examples
```

For a native test fixture that may stall, add `// TIMEOUT: 30` to the
source. The build and executable share the 30-second budget. On expiry,
`brievc test` reports the phase, elapsed time, and available output tails.
Test blocks executed by the interpreter use their own evaluation limits.


The four companion programs have matching `.golden` files. For example, the data-types program prints `2|12|12`. It counts two shapes and calculates their areas. Its circle uses `3 * r * r` and the rectangle uses `width * height`. Both areas happen to equal 12.

## Exercise

Change the rectangle to width 3 and height 5 in a scratch copy. The expected output is `2|12|15`. If the last two fields were accidentally swapped, the original example could hide the error. Distinct test values expose it.

[Unit test blocks](../docs/guides/unit-test-blocks.md) · [Deterministic testing](../docs/guides/deterministic-testing.md)
