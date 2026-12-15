# Who runs the next step?

The dock has a batch of four crates and room for three. A helper can report that one crate remains. The process must decide whether to signal failure to its caller.

```briev
defn leftover(batch: Int, room: Int) -> Int {
    when batch > room {
        term batch - room;
    };
    term 0;
};

node entry [beginprogram][true] {
    let pending: Int = leftover(4, 3);
    println!("Pending {}", pending);
    when pending > 0 {
        endprogram 2;
    };
    endprogram 0;
};
```

Save as `dispatch.bv` and build. In a shell run `./target/learn/dispatch` followed immediately by `echo $?`. Expect `Pending 1` and status 2. That 2 is a convention we chose for the caller. The printed number can vary independently.

## Trace the return

`beginprogram` admits the entry node at startup. Inside `leftover`, `term` delivers 1 back to the assignment. Execution continues at the print statement. `endprogram` finishes the whole process. Change the batch to three. Now the function reaches `term 0` and the node reaches its last line. The exit status becomes zero.

## Move a calculation to an accelerator

The [mini accelerator example](../examples/gpu/mini.abv) has a different driver. Read it as a specification of the values to fill.

```text
let i: Int = 0;
let dst: Int[64];

async node scale [i < 64][i == 64] {
    dst[i] = i * 2;
    i = i + 1;
    term;
};
```

At index 0 the destination receives 0. Index 7 receives 14. The last legal index is 63 and receives 126. Advancing from there gives 64, which satisfies the goal and closes the guard. If the assignment to `i` came first, the code would skip index zero and eventually try to write outside the array.

The generated host runner evaluates guards and dispatches eligible work to the GPU. Distinct indices here write distinct slots. If each calculation instead read the previous slot, the order in which results become available would matter.

## Check a dispatch

With a compatible driver and the prerequisites in the [accelerator guide](../docs/guides/running-abv.md), run the guide's two-node experiment.

```sh
./target/release/brievc run tests/fixtures/abv_guarded_dispatch.abv --out target/demo/gpu
```

The left array should start at 1 and end at 32. The right array stays zero because its guard stays false. Explain why checking only the left output would miss a runner that launched both bodies.

[Completion](../spec/SPEC.md#115-local-and-process-completion) · [Acceleration](../spec/SPEC.md#97-acceleration-accel)
