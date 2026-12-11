#!/bin/bash
cd /home/sal/vvf
C=target/iwc-work/iwc_census
echo "== 4k 128 frames $(date +%T)"
ffmpeg -v error -nostdin -threads 2 -ss 10 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 | taskset -c 3 $C 3840 2160 16
echo "== phone 128 frames $(date +%T)"
ffmpeg -v error -nostdin -threads 2 -i test-assets/raw_iphone_footage.MOV -map 0:v:0 -an -frames:v 128 -pix_fmt rgb24 -f rawvideo pipe:1 | taskset -c 3 $C 1440 1920 16
echo "== 4k 30 s $(date +%T)"
ffmpeg -v error -nostdin -threads 2 -ss 10 -t 30 -i experiments/4k-x9gDMk7hcCU/source/youtube-4k-av1.mp4 -map 0:v:0 -an -frames:v 720 -pix_fmt rgb24 -f rawvideo pipe:1 | taskset -c 3 $C 3840 2160 16
echo "== done $(date +%T)"
