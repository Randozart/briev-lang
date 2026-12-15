# Put a counter in the browser

The dock program advances whenever a node is eligible. A browser counter should advance when somebody clicks. We can keep the guard and let a button supply the event.

## Build one component

Save this complete file as `bay.rbv`.

```rbv
obj Bay {
    count: Int;

    txn arrive [count < 3][count <= 3] {
        count = count + 1;
        term;
    }

    txn clear [count > 0][count == 0] {
        count = 0;
        term;
    }
}

render Bay {
    <section>
        <span b-text="count"></span>
        <button b-trigger:click="arrive">Arrive</button>
        <button b-trigger:click="clear">Clear</button>
    </section>
}

let east: Bay = Bay { count: 1 };
let west: Bay = Bay { count: 0 };

<view>
    <h1>Loading bays</h1>
    <h2>East</h2>
    <east />
    <h2>West</h2>
    <west />
</view>
```

```sh
./target/release/brievc build bay.rbv --out target/learn/web
```

Open `target/learn/web/bay.html`. You should see East at one and West at zero.

## Trace one click

1. The east button's `b-trigger:click` names the transaction `arrive`.
2. The guard reads the east instance's `count`. One is below three.
3. The assignment stores two. The transaction ends with `term;`.
4. The `b-text` binding displays the updated count. West still reads zero.

Click East twice more. Only the first of those clicks can increase the count. At three, the guard prevents further arrivals. Click Clear and confirm that East returns to zero.

## Exercise

Add a third named instance that starts full. Give it its own heading and mount it with the same tag pattern as `east`. Its very first arrival should leave the count at three. Clear it and try again. The same component definition now handles three independent states.

Compare the [two-counter example](../examples/counter.rbv) with the [thermal monitor](../examples/readme/thermal-monitor.rbv). Both use the same event and display bindings. The monitor also has an alarm that remembers an earlier reading.

[Rendered Briev](../spec/SPEC.md#21-rendered-briev)
