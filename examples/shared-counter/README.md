# Shared RBV counter

Both pages import the `Counter` object and render fragment from
[`counter.rbv`](counter.rbv). The first page creates two named instances
seeded at 5 and 2. The second page has its own instance seeded at 3.

From the repository root, build each page and serve the output locally.

```sh
brievc build examples/shared-counter/first.rbv --out out/shared-counter
brievc build examples/shared-counter/second.rbv --out out/shared-counter
python3 -m http.server --bind 127.0.0.1 --directory out/shared-counter 8000
```

Open `http://127.0.0.1:8000/first.html` and
`http://127.0.0.1:8000/second.html`. Use `+` to increment a counter
up to 6 and **Reset** to return it to 0. Each control updates its own
counter. Add `--split` to both build commands to serve the generated
JavaScript and WebAssembly as separate files.
