# Games

Normalize Steam ACF, typed Epic manifest fields and manual rows. Merge stable IDs and retain owner art overrides. Cover lookup checks the owner override, then local Steam artwork, then prepares a SteamGridDB query for portrait covers. Epic launch targets use the encoded manifest identity. This module does no disk discovery, launch or downloading.

Run `cargo test -j 2 -p games`.
