# ONNX tensor copy bounds

Created 2026-11-29T13:20:30+01:00 (Europe/Amsterdam). The extracted candidate accepts hello
but rejects the kiosk parser at commit 867b48a62d06908e6b2b8823b96c49db1c241513.
Two integer copy helpers write count elements without a declared relationship
to the destination length. Retain the tensor_set precondition. Express the
copy bound and verify all callers and a checked downstream conv.onnx input.

The native two-element control printed 66. Changing the count to three was
rejected at the public copy call. The pinned kiosk parser ran on conv.onnx
and produced x followed by 0, as expected after its caller allocates an arena.
