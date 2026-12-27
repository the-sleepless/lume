# Vendored crates

`smithay/` is Smithay 0.7.1 from crates.io (MIT) with `smithay.patch` applied: the frame of an X11 window takes the depth of the window, so transparent windows, such as the overlay of GPU Screen Recorder, are not painted over black. Examples, benchmarks and their manifest entries were removed, and its warnings silenced.

To update, copy the new release here, apply the patch and drop it once Smithay does this itself.
