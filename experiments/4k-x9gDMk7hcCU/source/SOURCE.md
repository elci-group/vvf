# Source acquisition

URL: https://www.youtube.com/watch?v=x9gDMk7hcCU

Acquired the full video-only 3840×2160 AV1 stream with format id 401:

```sh
yt-dlp --no-playlist --no-part -f 401 -o youtube-4k-av1.mp4 'https://www.youtube.com/watch?v=x9gDMk7hcCU'
```

The source is preserved locally and ignored by Git. ffprobe metadata and SHA-256 are recorded in metadata.json and ../report.json. Audio was excluded. The experimental RGB reference is decoded from this already lossy AV1 video.
