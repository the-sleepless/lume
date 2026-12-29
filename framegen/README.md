# lume-framegen

Frame generation for Lume: creates the frame between two real ones. Lume runs it as `lume-framegen serve` while a game is on the screen; the other commands work on PNG files. It runs on the GPU (Vulkan compute). With PNG files it falls back to every core of the CPU when there is no usable GPU or it fails.

```bash
cargo run --release -- previous.png next.png output.png [--at 0.5]
cargo run --release -- bench [images folder]
cargo run --release -- probe 1920x1080
cargo run --release -- score <frames folder> [scale, 25 to 150]
cargo test
```

Building needs `glslc` (package `shaderc`). The GPU needs Vulkan 1.3. Without subgroups of at least 32 (Intel), a slower version of the search runs: tested only by forcing it on an RX 550, where it takes about twice the time. The GPU tests do nothing on a machine without one.

`test/run.sh` runs a real recording, `test/original.mp4`, through the generator and replaces `test/org_vs_gen.mp4` (original on the left, doubled frame rate on the right). It needs `ffmpeg`. The videos are not versioned.

`--at` is the position between the two frames, above 0 and below 1.

With `LUME_FRAMEGEN_RECORD=<folder>` in its environment, `serve` keeps the last 60 frames of the game, before any video compression, and writes them there as PNG files with their times when it ends. `score` reads that folder. It takes about 250 MB of memory and some time from the game.

How a frame is made (`motion.rs` and `warp.rs` on the CPU; `gpu.rs` runs the same steps from `shaders/`, so a change in one goes to the other, except the motion of the frames before, which only the GPU has, because only a game gives it):

0. Brightness: when most places of the picture got brighter or darker by the same factor, as in a fade, the frames are compared as if they had not. What kept its brightness, or is drawn and changed with the rest without moving, is interface. A fade that takes away more than about a third of the light in one frame is not followed: it lasts a few frames, and the average of both is clean.
1. Search: looks in each real frame for where its 8x8 blocks go in the other one, from a copy 16 times smaller up to half the size. After each size, a vector unlike its neighbours is replaced by one of theirs. The copy 8 times smaller is also searched over the whole reach, every two pixels, because a block of the smallest one covers 128 pixels, where several motions meet. At the end, flat blocks (a clear sky), which match almost anywhere, take the motion around them. Then the blocks move to the new frame, where the final vectors are adjusted at full size, and a block takes the vector of a neighbour when it fits those around better for almost the same difference. On the GPU, what was found between the two frames before is tried too, because what moved goes on moving. Searching only from the new frame would lose small, fast objects, because the background seen on both sides of them matches better.
2. Warp: moves the pixels of both frames and mixes them. Each pixel tries the vectors of the four nearest blocks, or one between them where they agree, and the two motions that meet there, if any. Where several compete, not moving at all is one more (a character that the camera follows, the interface), and a motion unlike what was found in the real frames at the places it joins counts less, because two dark things look alike without being the same. Those under which both frames look alike count more, so edges do not follow the blocks. What no motion explains comes from the only frame where it is visible.
3. Text: what stays still over a moving scene is kept as it is, and the blocks under it take the motion around them.
4. Doubt: where the vectors are in disorder or the frames differ under them, the result fades into the plain average of the frames. A part of the frame where most of what moves is like that does it whole: nearly all of it in a flash, the near side in a very fast turn. Blocks that change little weigh little in this, and those that leave the picture, which cannot be compared, follow what is around them. It shows as a double image instead of misplaced blocks. When the frames show different places (a cut), the nearest frame is shown there instead: the histograms of brightness of 16 parts of the picture tell, compared without the change of a fade. In a recorded game, 90% of the neighbouring frames differ by less than 0.25 and cuts by 0.93; it counts from 0.45.

The scale is the size of the copies in which motion is searched, in hundredths of the frame; the pixels always come from the whole frames. Above 100, the average of several searches is used (125: 50 and 100; 150: 50, 75 and 100), which was better than each of them in most scenes measured, while a copy larger than the frame was not. At 1366x768 on an RX 550, the first and each other frame: 25% takes 2.5 and 1 ms, 50% 4.2 and 1.8, 100% 10.7 and 5. On a recorded game 75% was barely better than 50%, so Lume uses 50% in two of its three quality modes (Performance, with the lighter search, and Balanced) and 100% in Quality.

The lighter search tries fewer motions and leaves flat areas as found: at 1366x768, 50% goes from 4.2 to 2.8 ms. It has no search over the whole reach at the second size, so fast objects are lost more often.

More frames between the same two reuse steps 1 up to the move to the new frame, with the same result: on an RX 550 each one takes about half of the first.

`probe` prints a line for each quality mode of Lume: scale, whether it is the lighter one, and the microseconds of the first frame and of each other. Lume's "Use recommended" picks from it.

`serve` talks to Lume through its standard input, a socket (`src/protocol.rs`). The frames stay in the memory of the card (`src/gpu/share.rs`), and any failure ends the process.

Searching from the real frames, filtering the vectors not letting still flat areas decide, and preferring the faster motion where two blocks land in the same place are ideas from AMD FidelityFX Optical Flow and Frame Interpolation. Trying no motion as one more candidate and checking each one against the motion of the real frames are ideas from the description of [ps5-framegen](https://github.com/Swordpdf/ps5-framegen). Detecting cuts by histograms of parts of the picture also is an idea from FidelityFX. No code comes from any of them.

Tried without a gain in `bench` and `score`, and left out: taking a pixel from one frame only where the motions found in the two disagree, giving up on a motion sooner, weighing the vectors of the blocks by likeness of brightness, and filling what no motion explains with the slowest motion around.

`bench` draws synthetic 1280x720 scenes with known motion (an object over a still background, a turning camera, the same camera under still text, behind an object or behind thin poles, fading, behind a translucent panel, behind a character that moves its arms and legs, behind a wide wall that passes the other way, and cutting to another place), generates the middle frame with this method (`cpu`, and on the GPU the three quality modes: `light`, `half` and `gpu`, after two pairs of frames before) and with a plain average (`blend`, the baseline), and compares it with the exact one:

- PSNR (RGB) and SSIM (luma, 8x8 windows): higher is better.
- Worst region: lowest SSIM among 64x64 regions, for artifacts that the average hides.
- Focus: SSIM of what the scene is about, the text or the character.
- Flicker: how much the error changes between the frames at 1/4, 1/2 and 3/4. Lower is better.
- Time: median, for generating the frame only. On the GPU, copies between it and the CPU are not included.

With a folder, it also saves the generated and exact frames as PNG, replacing files of the same name.

`score` takes the frames of a recording (PNG files, in the order of their names), hides every other one, generates it from its neighbours and compares it with the hidden one, at the place between them that fits it best, because recordings seldom have even times. The motion is twice that of the recording, so the scores are lower than in use.
