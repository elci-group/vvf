# Source

URL: https://www.youtube.com/watch?v=6HNFGLCaVFI ("Tory Lanez - The Color Violet (Live) [Official Music Video]"), supplied as the picture source for a 15-second downscale probe.

Video only. No audio track was downloaded or measured.

```sh
yt-dlp --no-playlist --no-part -f 399 -o youtube-1080.mp4 'https://www.youtube.com/watch?v=6HNFGLCaVFI'
```

| File | What it is | SHA-256 |
|---|---|---|
| youtube-1080.mp4 | AV1, 1920×1080, yuv420p, tv range, bt.709, 24000/1001 fps, 255.088 s | `aa963d2ae877c14956339a670b3e1eed9375f124c63e7c4cf67486ea2c35a3f5` |

The probe uses the frames whose timestamps start before 15 seconds: 360 frames, about 15.015 s. The rest of the file is not measured.

```sh
gcc -O3 -std=c11 -Wall -Wextra -Werror -o rung ../rung.c -lm
ffmpeg -v error -nostdin -t 15 -i youtube-1080.mp4 -an -f rawvideo -pix_fmt rgb24 pipe:1 \
  | ../rung 1920 1080 ..
```

The smaller frames are integer-weight area pools of that RGB decode (1280×720, 854×480, 426×240). They are not stored and not encoded. The 1080p file is a lossy YouTube encode, so the ladder measures what survives a further pool of that encode, not a camera master.
