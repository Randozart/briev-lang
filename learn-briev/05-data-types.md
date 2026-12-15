# Records, alternatives, and lists

A refrigerated crate carries a sensor ID and a temperature. You need both to interpret a reading. Storing IDs in one list and temperatures in another makes a simple mistake possible. Sort one list, and every reading can end up assigned to the wrong crate.

## Keep related values together

```briev
obj Reading {
    sensor: Int;
    celsius: Int;
};

node entry [beginprogram][true] {
    let first: Reading = Reading { sensor: 7, celsius: 23 };
    println!("Sensor {} measured {} C", first.sensor, first.celsius);
    endprogram 0;
};
```

The type declaration gives each field a name and a type. The constructor supplies values. The dot selects one field of a particular instance. Read `first.sensor` as “the sensor field of first.” This prints `Sensor 7 measured 23 C`.

## Give different cases different data

A delivery is either a number of ordinary crates or a refrigerated batch with a temperature. An enum lets each case carry exactly the information it requires.

```briev
enum Delivery {
    Ordinary(Int),
    Chilled(Int, Int),
};

defn crates(d: Delivery) -> Int {
    term match d {
        Ordinary(n) => n,
        Chilled(n, degrees) => n,
    };
};

node entry [beginprogram][true] {
    let queue: List<Delivery> = [Ordinary(3), Chilled(2, 4)];
    println!(queue.Count#());
    println!(crates(queue[0]) + crates(queue[1]));
    endprogram 0;
};
```

The list contains two deliveries, and those deliveries contain five crates. The first printed number measures the list. The second uses a function that knows what each element means. The variable `degrees` is only available in the chilled arm. We can count crates without consulting it.

## Read the bounds

Index zero selects the first element. With two deliveries, the final valid index is one. `Count#()` returns two, which is already beyond the last element. Before indexing a possibly empty queue, check that it has at least one entry.

## Exercise

Append `Ordinary(6)` to the literal. Predict the two outputs before running. The first becomes 3. The second stays 5 because it still reads only positions zero and one. Include `crates(queue[2])` to reach 11. For variable-sized inputs you would iterate instead, as in the sensor replay in the patterns lesson.

[Shape and list companion](examples/ch05_data_types.bv) · [Declarations](../spec/SPEC.md#8-declarations)
