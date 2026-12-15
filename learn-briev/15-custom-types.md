# Make a unit part of the type

A manifest lists loose crates and sealed pallets. One pallet holds twelve crates. Adding the numbers on the manifest directly would turn two pallets and three loose crates into a five-crate shipment.

## Make the caller choose a unit

```briev
enum Quantity {
    Loose(Int),
    Pallets(Int),
};

defn as_crates(q: Quantity) -> Int {
    term match q {
        Loose(n) => n,
        Pallets(n) => n * 12,
    };
};

node entry [beginprogram][true] {
    println!(as_crates(Pallets(2)) + as_crates(Loose(3)));
    endprogram 0;
};
```

Follow the two calls independently. Each pattern extracts a number into its own local `n`. The pallet arm turns 2 into 24. The loose arm returns 3 unchanged. Addition now combines values measured in crates. Expect 27.

The type makes a unit mandatory. It still permits `Pallets(-2)`. Decide whether negative counts mean returns or invalid input before using this for stock control.

## Change the representation

Suppose a single shipment always has both a pallet count and a loose count. A record can store those together. Try this as a separate program.

```briev
obj Shipment {
    pallets: Int;
    loose: Int;
};

defn total(s: Shipment) -> Int {
    term s.pallets * 12 + s.loose;
};

node entry [beginprogram][true] {
    let order: Shipment = Shipment { pallets: 2, loose: 3 };
    println!(total(order));
    endprogram 0;
};
```

Both programs print 27. The enum models one line of the manifest. The record models a summary. Can you recover how many separate pallet lines the operator entered from the record? Both one line of two pallets and two lines of one pallet collapse to the same summary.

## When would a protocol help?

An `impl` attaches behavior such as an operator binding to a type. A `proto` describes a semantic category and constrains conversions. Within one protocol the compiler requires conversion paths to agree. Consider converting two pallets directly to crates or first to bundles of six. Four bundles and twenty-four crates agree. A route that rounds away a partial bundle could lose loose crates. Keep that rounding decision visible in a named function.

## Exercise

Add a `Bundles(Int)` case and an arm multiplying by six. Replace one of the two pallets with two bundles. You should still get 27. Test a single bundle on its own as well. A mistaken multiplier of twelve would now be easy to spot.

[Types](../spec/SPEC.md#85-type) · [Protocols](../spec/SPEC.md#87-proto) · [Implementations](../spec/SPEC.md#88-impl)
