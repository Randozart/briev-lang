# Explicit float literal width

Created 2026-11-29T13:11:58+01:00 (Europe/Amsterdam). At 80c06ca27,
issue 153 prints 0 then -4096. An explicit cast target supplies the width
of a direct decimal literal just as a binding annotation does. Encode
positive and negated literals there before conversion on both emitters.
Named Float values must still widen from their stored precision. Check
the original program and a named binary32 control, plus the backend gates.
