# The fireplace

`fireplace.mp4` is the video the add-on shows when nothing else is chosen. The add-on carries it in its library, so nothing is downloaded.

- **From:** ["Fireplace Close Up - Slow Motion"](https://archive.org/details/FireCUPhotoJPEG) by Jeffrey Beach (Beachfront Productions), on the Internet Archive.
- **Licence:** [Creative Commons Attribution 3.0](https://creativecommons.org/licenses/by/3.0/).
- **Changed:** played at twice the speed of the slow motion (every picture is two of the original's, blended), the end faded into the start so that it repeats without a jump, the sound left out, and encoded again as H.264, 1920 × 1080, 24 pictures a second, 38 seconds.

Anyone who passes the add-on on has to keep this credit.

It was made from the item's `Fire CU WMV.wmv` with:

```
ffmpeg -i "Fire CU WMV.wmv" -an -filter_complex "[0:v]setpts=PTS-STARTPTS,tmix=frames=2,framestep=2,setpts=N/24/TB,fps=24,split[a][b];[a]trim=1.5:39.5,setpts=PTS-STARTPTS,fps=24,settb=1/24[m];[b]trim=0:1.5,setpts=PTS-STARTPTS,fps=24,settb=1/24[h];[m][h]xfade=transition=fade:duration=1.5:offset=36.5,format=yuv420p[v]" -map "[v]" -c:v libx264 -preset medium -crf 23 -tune film -x264-params aq-mode=3 -profile:v high -level 4.0 -g 48 -movflags +faststart -map_metadata -1 fireplace.mp4
```
