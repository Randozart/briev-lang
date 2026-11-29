# Installed standard library resolution

Created 2026-11-29T13:50:43+01:00 (Europe/Amsterdam), baseline 6aa4b0909.
The Ubuntu archive running at /work/briev-v1.0.0 picked /lib in its duplicate
development-layout probe before reaching its sibling standard library.
Retain explicit environment and CLI overrides and project fallbacks. Share
executable-relative discovery and require an actual Briev std directory.
Reproduce with an unrelated lib directory two levels above a shipped package,
then verify both installed and missing-prelude controls and the Ubuntu smoke.

The isolated consumer also exposed a compile-time checkout path in the native
test runner. Resolve its C runtime from the same installed resource root;
exercise both build and test in the checkout-free workflow.

The misleading-ancestor and missing-prelude controls both passed.
The final archive check runs the CLI in an Ubuntu root filesystem with no
source checkout mounted and no stdlib path override.
