# Briev

Briev is a systems language for writing programs as state transitions. When I draw a flowchart, I usually know what has to be true to get from one box to the next. I wanted a way to put that knowledge in the program.

It’s pronounced *Brief*. That was the original name, but it turns out quite a few people had already had that idea.

The declarative side owes a lot to Linus Åkesson’s *Dialog*. You can describe a world with predicates, and the system can work out what happens when somebody does something in it. I wanted to see how far I could take that idea in a systems language. Rust was an influence too. I like a compiler that catches a bad assumption while I can still see where I made it. And the reactor loop? That was inspired by, well... React.

<table>
<tr>
<td rowspan="2" align="center"><img src="assets/syn_present.png" width="200" alt="Syn presenting the Briev family"><br><strong>Syn, the Cybersphinx</strong><br><sub>For those people who like a mascot to come with their language.</sub></td>
<td align="center"><img src="assets/briev-logo.svg" width="135" alt="Briev"><br>Native · <code>.bv</code></td>
<td align="center"><img src="assets/r-briev-logo.svg" width="135" alt="Rendered Briev"><br>Web · <code>.rbv</code></td>
<td align="center"><img src="assets/a-briev-logo.svg" width="135" alt="Accelerated Briev"><br>GPU · <code>.abv</code></td>
</tr>
<tr>
<td align="center"><img src="assets/e-briev-logo.svg" width="135" alt="Electronics Briev"><br>Electronics · <code>.ebv</code></td>
<td align="center"><img src="assets/s-briev-logo.svg" width="135" alt="Silicon Briev"><br>Silicon · <code>.sbv</code></td>
<td align="center"><img src="assets/d-briev-logo.svg" width="135" alt="Data Briev"><br>Data · <code>.dbv</code></td>
</tr>
</table>

## What does that look like?

Suppose I want a counter to print the numbers one through three. I know what the state looks like when I start, when another increment makes sense, and where I want to end up. In Briev I can write those things down directly.

```briev
let count: Int = 0;

node increment [count < 3][count == 3] {
    count = count + 1;
    println!(count);
    term;
};
```

The first pair of brackets says when the node can fire. The second gives its goal. After the first increment, `count` is one. That is a perfectly good intermediate state. `term;` ends that firing, and the node is eligible to fire again. At three, the goal holds and the guard is false.

That distinction matters to me. A contract like `[count == 3]` would be wrong if it meant “every increment produces three.” Here it tells you where the work is going. For the details of what the compiler can prove today, see the [language specification](spec/SPEC.md). For why I wanted to write programs this way in the first place, see [Topology over Timing](PRAXIS.md).

## Try it

The commands below were tested on Linux. For a fresh checkout, the [CI setup](.github/actions/compiler-tools/action.yml) lists the Rust, LLVM and solver tools used to build and test the compiler.

Save the example above as `counter.bv` in the repository root, then run it.

```sh
cargo build --release --bin brievc
./target/release/brievc build counter.bv --out target/demo/native
./target/demo/native/counter
```

For the web version, try the counter already in the repository. Its state starts at five, and the buttons call transactions on the counter object. The markup and the transactions live in the [same source file](examples/counter.rbv).

```sh
./target/release/brievc build examples/counter.rbv --out target/demo/web
```

Open `target/demo/web/counter.html` in a browser. The first **+** should take the seeded counter from five to six. There’s a second counter on the page so you can see what happens to the other instance when you click.

## Where the project stands

I’m currently working on getting native Briev (`.bv`) and Rendered Briev (`.rbv`) stable. The [native release checklist](docs/plans/2026-11-29-124349-native-linux-release-qualification.md) records what works from the unpacked compiler and what still needs fixing. The [web readiness report](docs/plans/2026-11-29-114936-native-web-readiness-and-artifacts.md) covers the browser checks.

The same design is being explored for GPU kernels (`.abv`), electronics (`.ebv`), and silicon (`.sbv`). A square is a square whether it’s drawn in the sand or forged in steel. How much of a program survives that change of material? That’s the part I’m still finding out. If you’re here to write a program, start with the [tutorial](learn-briev/00-welcome.md) or browse the [examples](examples).

## A note on authorship

I’m Randy Smits-Schreuder Goedheijt. The language design is mine. A lot of the compiler implementation was done with LLMs, and I use tests and manual checks to see whether the compiler actually does what I asked for. That also explains the veritable library of Markdown in this repository. When a tool keeps trying to turn your language into one it already knows, it helps to have the decision written down somewhere.

Otto Westerlund has contributed to the compiler, networking libraries and browser support, among other things. His [contribution record](docs/contributors/otto-westerlund.md) and the [authors list](AUTHORS.md) give the details.

If you’ve gotten this far, I thank you for reading, and I hope you will have enjoyed your *Briev* time here so far.

Regards,

**Randy**

The compiler is licensed under Apache-2.0 with the LLVM exception. See the [license](LICENSE) and [notice](NOTICE) for the terms, including the compiled-output exception.
