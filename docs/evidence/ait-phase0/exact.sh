#!/bin/bash
# AIT P0 exactness: libaom lossless AV1 -> Intel VA-API decode vs source
set -u
D=/dev/dri/renderD128
for fmt in gray yuv420p yuv444p; do
  ffmpeg -v error -y -f lavfi -i "testsrc2=s=256x256:r=8,noise=alls=40:allf=t,format=$fmt" -frames:v 8 -f rawvideo src_$fmt.raw
  ffmpeg -v error -y -f rawvideo -pix_fmt $fmt -s 256x256 -r 8 -i src_$fmt.raw -c:v libaom-av1 -aom-params lossless=1 -cpu-used 8 -g 8 l_$fmt.ivf
  ffprobe -v error -show_entries stream=profile,pix_fmt -of csv=p=0 l_$fmt.ivf | sed "s/^/$fmt probe: /"
  # software (libdav1d) decode
  ffmpeg -v error -y -c:v libdav1d -i l_$fmt.ivf -f rawvideo -pix_fmt $fmt sw_$fmt.raw
  # hardware decode: frames stay on the GPU, then download; fails if hw unsupported
  if ffmpeg -v error -y -hwaccel vaapi -hwaccel_device $D -hwaccel_output_format vaapi -i l_$fmt.ivf \
       -vf "hwdownload,format=nv12" -f rawvideo hw_$fmt.nv12 2>hw_$fmt.err; then
     # compare luma planes only (hw output is NV12)
     python3 - "$fmt" <<'PY'
import sys
fmt=sys.argv[1]; W=H=256; n=8
src=open(f'src_{fmt}.raw','rb').read(); sw=open(f'sw_{fmt}.raw','rb').read(); hw=open(f'hw_{fmt}.nv12','rb').read()
fs={'gray':W*H,'yuv420p':W*H*3//2,'yuv444p':W*H*3}[fmt]
def y(buf,size,i): return buf[i*size:i*size+W*H]
ok_sw=all(y(src,fs,i)==y(sw,fs,i) for i in range(n)); ok_full=src==sw
ok_hw=all(y(src,fs,i)==y(hw,W*H*3//2,i) for i in range(n))
c=''
if fmt=='yuv420p': ok_c=all(src[i*fs+W*H:(i+1)*fs]==bytes(hw[i*W*H*3//2+W*H:(i+1)*W*H*3//2][k] for k in range(0,W*H//2,2))+bytes(hw[i*W*H*3//2+W*H:(i+1)*W*H*3//2][k] for k in range(1,W*H//2,2)) for i in range(n)); c=f' hw-chroma-exact={ok_c}'
print(f'{fmt}: sw-all-planes-exact={ok_full} hw-luma-exact={ok_hw}{c} hw-bytes={len(hw)}')
PY
  else echo "$fmt: HW DECODE FAILED: $(tail -2 hw_$fmt.err | tr '\n' ' ')"; fi
done
