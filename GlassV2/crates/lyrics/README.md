# Lyrics in the V2 island

Local files use UTF-8 and the exact name `Artist - Title.lrc` or `Artist - Title.txt`. For a missing artist use `Title` alone. The default folder is `%USERPROFILE%\Music\Lyrics`. Set `lyrics_folder` to an absolute local drive path to change it. Set `lyrics_src_folder=0` to skip it. Add lyrics reads clipboard text only when clicked and keeps it in memory for the current track.

Network lookup defaults to off. To send track metadata to a trusted server, set `lyrics_network=1` in V2 and configure `lyrics_custom_url`. An example template is `https://example.invalid/lyrics?t={title}&a={artist}&d={duration}`. The title placeholder is required. Artist and duration in seconds are optional. Placeholders belong in the query only. Use no secrets. Set `lyrics_src_custom=0` to disable that source or `lyrics=0` to disable lookup altogether.

The HTTPS GET accepts a UTF-8 LRC or plain text response, a JSON object with `syncedLyrics`, `plainLyrics` or `lyrics`, or an array whose first element is such an object. The limit is 1 MiB. Local timed lyrics win. A timed server response beats local plain text. Plain text uses estimated timing. Enhanced LRC word timestamps are preferred to estimates. A later response cannot replace a paste or a different song.

V2 skips scripts, automatic vendor fallbacks, disk caches, fuzzy filename searches, authentication, cookies and redirects. V1 settings are read-only. In-session adjustments and pasted lyrics are discarded on track change.
