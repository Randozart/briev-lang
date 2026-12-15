# State, arithmetic, and branches

A carrier charges four credits per crate. The customer has fifteen credits. How many whole crates can they send, and how much credit is left?

```briev
let credits: Int = 15;
let price: Int = 4;
let crates: Int = credits / price;
let left: Int = credits - crates * price;
println!("{} crates, {} credits left", crates, left);
```

The output is `3 crates, 3 credits left`. Both inputs to division are integers. For these positive values, the result counts complete purchases. Multiplication happens before subtraction, so `left` evaluates to `15 - 12`.

## Type, name, and value

In `let credits: Int = 15;`, the identifier is `credits`, its type is `Int`, and its initial value is 15. A type tells the compiler which operations apply. The text `"15"` contains two characters. Writing it in quotes changes how you can use it.

If the price is fixed by the program, try `const price: Int = 4;` in place of its declaration. A constant is known during compilation. A value supplied by a customer would need to be read when the program runs.

## Test a condition before acting

Replace the program with a check for a single purchase.

```briev
let credits: Int = 4;
let price: Int = 4;
when credits >= price {
    println!("Purchase allowed");
};
when credits < price {
    println!("Insufficient credit");
};
```

Equality belongs to the first branch. The second guard covers every smaller balance. Set the balance to 3, 4 and 5 in turn. Exactly one message should appear each time.

## Catch an accidental second action

Two `when` statements evaluate independently. Change the first body to spend the money before the second check.

```briev
let credits: Int = 4;
when credits >= 4 {
    credits = credits - 4;
    println!("Purchased");
};
when credits < 4 {
    println!("Balance below four");
};
```

Both lines appear. The second condition reads zero. To answer whether the **original** balance was enough, save that comparison in a `Bool` before spending anything. To answer whether a **second** purchase is possible, the updated balance is the right input.

## Exercise

Predict the shipping result for 20 credits and a price of 6. Check your prediction by changing the first script. Three crates cost 18 credits, leaving two. Before accepting a price supplied at runtime, guard the division against zero.

[More practice with arithmetic and grades](examples/ch01_basics.bv)
