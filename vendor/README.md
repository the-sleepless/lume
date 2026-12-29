# Vendored crates

`smithay/` is Smithay 0.7.1 from crates.io (MIT) with `smithay.patch` applied: the frame of an X11 window takes the depth of the window, so transparent windows, such as the overlay of GPU Screen Recorder, are not painted over black; frames can be shown without waiting for the refresh (`DrmSurface::use_async_flips`), for frame generation without VSync; pasting in an X11 window does not get the answer of the paste before; and what a client tells about its text field is known without an input method (`TextInputHandle::field` and `insert`), for assistants to write. Examples, benchmarks and their manifest entries were removed, and its warnings silenced.

To update, copy the new release here, apply the patch and drop each part once Smithay does it itself.
