# Patch

Slint 1.19.1 leaves Skia glyph edging grayscale and the software surface pixel geometry unspecified.
On Windows this patch enables subpixel glyph edging and declares an RGB horizontal software surface so text renders with ClearType-style LCD antialiasing. Other platforms keep grayscale text, since the Steam Frame's VR compositor resamples the overlay texture.
Partial rendering is off because fresh software buffers otherwise contain unpainted regions after page changes.
