# Source acquisition

URL: https://www.youtube.com/watch?v=08p30IpgaPw ("Sony FX3 Cinematic 4k- NBA Bulls vs Clippers", 60 s), supplied by the user as the first real-audio test source for VVF-AUD-001.

```sh
yt-dlp --no-playlist --no-part -f 251 -o youtube-opus251.webm 'https://www.youtube.com/watch?v=08p30IpgaPw'
ffmpeg -v error -nostdin -i youtube-opus251.webm -c:a pcm_s16le decoded-s16.wav
```

| File | SHA-256 |
|---|---|
| youtube-opus251.webm (Opus, 48 kHz stereo, ~132 kb/s) | 35bca6887ac463769869096334be5f6634f58104493094c1dc55189403a2d47b |
| decoded-s16.wav (pcm_s16le, 48 kHz, 2 ch, 60.116 s) | 4ae3b3c0c133101522a934972c79c7baaaeb41a2391e69935922102a3e744cab |

Media files are ignored by Git. **Caveat:** the PCM is decoded from a lossy Opus stream, so it lacks content above Opus's cutoff and has codec-shaped noise. Lossless results on it are real-signal evidence, but not studio-master corpus qualification.
