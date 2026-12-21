# Gemini

advise requires explicit consent and a fixed topic. Unknown inputs fail closed. The request uses a mockable transport, with no credentials or live network backend here. The client reads at most 65,537 bytes from the returned stream and rejects anything over 64 KiB. A live transport must stream without buffering the whole reply, enforce the fixed origin and keep keys in Credential Manager. Responses are untrusted.

Run `cargo test -j 2 -p gemini`.
