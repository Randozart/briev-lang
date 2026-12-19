# Native test executable reuse

Baseline: every program fixture deletes its output and invokes build. Compare cold and warm runs of the same fixture, checking executable identity and fresh runtime output. Record resolved build inputs from the compiler, verify content before reuse and serialize same-output runs. Keep compile failures and interpreter blocks live. Document cache behavior in docs/architecture/test-runner.md and exercise invalidation in tier2_test_runner.
