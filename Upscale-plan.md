# Upscaling in Slider: research notes

Status: research only, nothing is built. Last checked: 2026-12-27. Prices and models change fast, so recheck them first.

## Goal

Upscale the photo or art on screen from inside Slider and save the result as a copy. Most photos have people in them.

## Where it stands

- **Photos: SeedVR2 through the fal.ai API** is the first candidate, Topaz Wonder 3.5 the second. Neither has been tried on our own photos yet.
- **Art: local Real-ESRGAN** (`realesrgan-x4plus-anime`). It's free, but its quality on real art hasn't been judged yet.
- Local ESRGAN-type models were not good enough for real photos (see below).

## Next steps

1. Run the same few photos of people through SeedVR2 and Wonder 3.5 on fal.ai. Compare likeness and skin at normal viewing size.
2. Try `realesrgan-x4plus-anime` on real art.
3. Decide whether uploading people's photos to a third party is acceptable. Read fal.ai's retention and privacy terms (not checked yet).
4. Read the API schemas on fal.ai: input upload, output size limits, scale options.
5. Check the licence of every model before shipping it.
6. Only then design the feature.

## Hosted options

| Option | Price | Notes |
|---|---|---|
| [SeedVR2](https://fal.ai/models/fal-ai/seedvr/upscale/image) | $0.001/MP, about $0.016 for 16 MP | Best at keeping likeness; can invent pores and wrinkles |
| Topaz Wonder 3.5 (fal.ai `topaz/upscale/image/generative`) | $0.24 per 24 MP, from [fal's article](https://fal.ai/learn/tools/image-to-image-upscalers), endpoint page not checked | Natural skin; Wonder 3 changed facial features more |
| [Crystal](https://fal.ai/models/clarityai/crystal-upscaler) | $0.016/MP, about $0.26 for 16 MP | Made for portraits, has a creativity setting |
| [Bigjpg API](https://bigjpg.com/api) | $6 / 2 months (500 images a month), $12 / 6 months (1,000), $22 / 12 months (2,000) | Paid plans only; `art` and `photo` styles, noise reduction, up to 16x, 50 MB per file |
| [WaveSpeed Real-ESRGAN](https://wavespeed.ai/models/wavespeed-ai/real-esrgan) | $0.0024 per image | Output is about 4 MP, no style choice |

The older fal.ai endpoint `fal-ai/topaz/upscale/image` is due to be removed on 2027-01-16, so don't build on it.

Bigjpg flow: `POST /api/img_upload`, `PUT` the file, `POST /api/task/`, then poll `GET /api/task/{id}`. Auth is the `X-API-KEY` header.

## What the tests say

- [Blind comparison](https://nickdalephotography.substack.com/p/ai-upscaler-for-client-files) (Everypixel, 13 evaluators, 264 pairs): Topaz Wonder 3 beat SeedVR2 on natural faces, 52% to 14%. SeedVR2 was preferred for likeness. Evaluators often disagreed, half the images were AI-generated, and we read this second-hand.
- [Local test](https://dev.to/furkangozukara/best-local-ai-image-upscaler-seedvr2-supir-upscayl-tested-4p08) on two real photos: SeedVR2 7B stayed closest to the faces, Real-ESRGAN and Upscayl smoothed the skin, SUPIR changed a man's glasses.
- [CellCog test](https://cellcog.ai/blog/ai-image-upscalers-tested/): the opposite view. On one old portrait SeedVR2 drew wrinkles and pores, while Bria Upscale Exact, Recraft Crisp and Topaz High Fidelity kept the same person. Worth trying if SeedVR2 looks too rough.
- Many of these authors sell upscaling tools. No Reddit threads turned up in the search.

## Local models we tried

Test machine: Intel Mac, macOS 13, Radeon Pro 575 with 4 GB.

Tried on real photos:

- `realesrgan-x4plus`: too blurry.
- `ultrasharp-4x`: looks like generative art.

Tried only on a 256×256 beach sample, no people:

- `ultramix-balanced-4x`: close to UltraSharp.
- `remacri-4x`, `4x_NMKD-Siax_200k`: fake outlines on rocks.
- `high-fidelity-4x`: scaly pattern in the sand.
- `4xLSDIR`: visible grid.
- `upscayl-standard-4x`, `RealESRGAN_General_x4_v3`: smeared texture.
- `4xNomos8kSC` mixed 50/50 with a Lanczos resize: the most natural of the local results, but softer.

SeedVR2 locally: the [ComfyUI version](https://github.com/numz/ComfyUI-SeedVR2_VideoUpscaler) mentions only Apple Silicon Macs and is no longer maintained (ComfyUI has native support now). Worth another look once Slider runs on Apple Silicon.

## Technical notes

- [Real-ESRGAN v0.2.5.0](https://github.com/xinntao/Real-ESRGAN/releases/tag/v0.2.5.0) has a ready macOS build (x86_64 and arm64, 52 MB). The tool is MIT. It also runs Upscayl's models through `-m`.
- [upscayl-bin](https://github.com/upscayl/upscayl-ncnn) is AGPL-3.0, so avoid bundling it.
- More models: [upscayl](https://github.com/upscayl/upscayl) and [custom-models](https://github.com/upscayl/custom-models). Their licences are not checked.
- The Real-ESRGAN tool segfaults when the model is missing from its folder. Check that the files exist first.
- `upscayl-bin` exits with 0 even when it can't read the image. Check that the output file exists.
- `upscayl-bin` can't read HEIC. Decode it first (Slider already uses ImageIO for that).
- Apply the EXIF rotation before upscaling, as the mix script does.
- Speed: 1500×1000 took 37 s at 4x with UltraSharp in `upscayl-bin`. By that rate 12 MP takes about 5 minutes, so it has to run in the background.

## Ideas for the feature

- Never overwrite the original, save a copy next to it.
- Run in the background and show progress, so the slideshow keeps going.
- Let the user pick art or photo. Ask before the first upload to a hosted service.
- Keep the API key out of the config that gets exported.

## Mix script

The local fallback for photos. It needs ffmpeg, the Real-ESRGAN folder at `esrgan-dl/x` and the `4xNomos8kSC` files in `upscayl-dl/photo-models`, both next to the script.

```sh
#!/bin/zsh
# usage: upscale-photo.sh INPUT OUTPUT.png [STRENGTH 0-100, default 50] [MODEL]
set -e
R=${0:A:h}
in=$1; out=$2; s=${3:-50}; model=${4:-4xNomos8kSC}
t=$(mktemp -d); trap 'rm -rf "$t"' EXIT
# normalise first: applies the camera rotation, which the upscaler ignores
ffmpeg -v error -y -i "$in" -frames:v 1 -pix_fmt rgb24 "$t/in.png"
"$R/esrgan-dl/x/realesrgan-ncnn-vulkan" -i "$t/in.png" -o "$t/ai.png" -m "$R/upscayl-dl/photo-models" -n "$model"
[[ -s "$t/ai.png" ]] || { echo "upscaling failed" >&2; exit 1; }
a=$(( s / 100.0 ))
ffmpeg -v error -y -i "$t/in.png" -i "$t/ai.png" -filter_complex \
  "[0]scale=iw*4:ih*4:flags=lanczos,format=gbrp[a];[1]format=gbrp[b];[a][b]blend=all_expr='A*(1-$a)+B*$a'" \
  -frames:v 1 "$out"
echo "saved $out"
```
