.arch armv8-a+simd
.section .text.ogen_raster, "ax"

// Portable plans also cover downscaling, magnification, clipped strips and
// repeated edge texels. Load each proven index; no speculative adjacent load.
.macro OGEN_SAMPLE lane, offset
    ldrh w8, [x2, #\offset]
    ldr w9, [x1, x8, lsl #2]
    ins v0.s[\lane], w9
    ldrh w8, [x2, #(\offset + 2)]
    ldr w9, [x1, x8, lsl #2]
    ins v1.s[\lane], w9
    ldrb w8, [x2, #(\offset + 4)]
    cmp w8, #0
    add w8, w8, #1
    csel w8, wzr, w8, eq
    orr w8, w8, w8, lsl #16
    ins v2.s[\lane], w8
.endm
.balign 16
.global ogen_sample_surface
.type ogen_sample_surface, %function
ogen_sample_surface:
    movi v20.4s, #0xff, msl #16
    movi v21.8h, #1, lsl #8
.Lsample_surface:
    OGEN_SAMPLE 0, 0
    OGEN_SAMPLE 1, 6
    OGEN_SAMPLE 2, 12
    OGEN_SAMPLE 3, 18
    add x2, x2, #24
    zip1 v16.4s, v2.4s, v2.4s
    zip2 v17.4s, v2.4s, v2.4s
    sub v18.8h, v21.8h, v16.8h
    sub v19.8h, v21.8h, v17.8h
    ushll v3.8h, v0.8b, #0
    ushll2 v4.8h, v0.16b, #0
    ushll v5.8h, v1.8b, #0
    ushll2 v6.8h, v1.16b, #0
    mul v3.8h, v3.8h, v18.8h
    mul v4.8h, v4.8h, v19.8h
    mla v3.8h, v5.8h, v16.8h
    mla v4.8h, v6.8h, v17.8h
    shrn v0.8b, v3.8h, #8
    shrn2 v0.16b, v4.8h, #8
    and v0.16b, v0.16b, v20.16b
    str q0, [x0], #16
    subs x3, x3, #1
    b.ne .Lsample_surface
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v6.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    movi v20.16b, #0
    movi v21.16b, #0
    ret
.size ogen_sample_surface, .-ogen_sample_surface

.balign 16
.global ogen_mix_surface
.type ogen_mix_surface, %function
ogen_mix_surface:
    // Caller handles endpoints. Each stage sums to 256 and narrows before
    // the next multiplication: no altered rounding and no row scratch.
    add w4, w4, #1
    mov w6, #256
    sub w7, w6, w4
    dup v16.16b, w7
    dup v17.16b, w4
    add w5, w5, #1
    sub w7, w6, w5
    dup v18.8h, w5
    dup v19.8h, w7
    movi v20.4s, #0xff, msl #16
.Lmix_surface:
    ldr q0, [x1], #16
    ldr q1, [x2], #16
    umull v2.8h, v0.8b, v16.8b
    umlal v2.8h, v1.8b, v17.8b
    umull2 v3.8h, v0.16b, v16.16b
    umlal2 v3.8h, v1.16b, v17.16b
    ushr v2.8h, v2.8h, #8
    ushr v3.8h, v3.8h, #8
    ldr q0, [x0]
    mul v2.8h, v2.8h, v18.8h
    mul v3.8h, v3.8h, v18.8h
    ushll v4.8h, v0.8b, #0
    ushll2 v5.8h, v0.16b, #0
    mla v2.8h, v4.8h, v19.8h
    mla v3.8h, v5.8h, v19.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v20.16b
    str q0, [x0], #16
    subs x3, x3, #1
    b.ne .Lmix_surface
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    movi v20.16b, #0
    ret
.size ogen_mix_surface, .-ogen_mix_surface

.balign 16
.global ogen_blend_color
.type ogen_blend_color, %function
ogen_blend_color:
    dup v0.4s, w2
    add w3, w3, #1
    mov w4, #256
    sub w4, w4, w3
    dup v16.16b, w3
    dup v17.16b, w4
    movi v18.4s, #0xff, msl #16
.Lblend_color:
    ld1 {v1.16b, v2.16b}, [x0]
    umull v3.8h, v1.8b, v17.8b
    umlal v3.8h, v0.8b, v16.8b
    umull2 v4.8h, v1.16b, v17.16b
    umlal2 v4.8h, v0.16b, v16.16b
    shrn v1.8b, v3.8h, #8
    shrn2 v1.16b, v4.8h, #8
    and v1.16b, v1.16b, v18.16b
    umull v3.8h, v2.8b, v17.8b
    umlal v3.8h, v0.8b, v16.8b
    umull2 v4.8h, v2.16b, v17.16b
    umlal2 v4.8h, v0.16b, v16.16b
    shrn v2.8b, v3.8h, #8
    shrn2 v2.16b, v4.8h, #8
    and v2.16b, v2.16b, v18.16b
    st1 {v1.16b, v2.16b}, [x0], #32
    subs x1, x1, #1
    b.ne .Lblend_color
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    ret
.size ogen_blend_color, .-ogen_blend_color

.balign 16
.global ogen_blend_backdrop
.type ogen_blend_backdrop, %function
ogen_blend_backdrop:
    dup v16.8h, w3
    movi v19.4s, #0xff, msl #16
    cmp w4, #255
    b.eq .Lbackdrop_opaque
    add w4, w4, #1
    mov w5, #256
    sub w5, w5, w4
    dup v17.8h, w4
    dup v18.8h, w5
.Lbackdrop_mix:
    ldr q0, [x1], #16
    ldr q1, [x0]
    ushll v2.8h, v0.8b, #0
    ushll2 v3.8h, v0.16b, #0
    mul v2.8h, v2.8h, v16.8h
    mul v3.8h, v3.8h, v16.8h
    ushr v2.8h, v2.8h, #8
    ushr v3.8h, v3.8h, #8
    mul v2.8h, v2.8h, v17.8h
    mul v3.8h, v3.8h, v17.8h
    ushll v4.8h, v1.8b, #0
    ushll2 v5.8h, v1.16b, #0
    mla v2.8h, v4.8h, v18.8h
    mla v3.8h, v5.8h, v18.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v19.16b
    str q0, [x0], #16
    subs x2, x2, #1
    b.ne .Lbackdrop_mix
    b .Lbackdrop_clear
.Lbackdrop_opaque:
    ldr q0, [x1], #16
    ushll v2.8h, v0.8b, #0
    ushll2 v3.8h, v0.16b, #0
    mul v2.8h, v2.8h, v16.8h
    mul v3.8h, v3.8h, v16.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v19.16b
    str q0, [x0], #16
    subs x2, x2, #1
    b.ne .Lbackdrop_opaque
.Lbackdrop_clear:
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    ret
.size ogen_blend_backdrop, .-ogen_blend_backdrop

.balign 16
.global ogen_blend_surface
.type ogen_blend_surface, %function
ogen_blend_surface:
    cbnz w4, .Lsurface_tinted
    cmp w5, #255
    b.ne .Lsurface_tinted
    // Untinted opaque texels need only the RGB mask, never either multiply.
    movi v20.4s, #0xff, msl #16
.Lsurface_copy:
    ldr q0, [x1], #16
    and v0.16b, v0.16b, v20.16b
    str q0, [x0], #16
    subs x2, x2, #1
    b.ne .Lsurface_copy
    b .Lsurface_clear
.Lsurface_tinted:
    // Tint weighting has explicit 0 and 256 endpoints, matching scalar blend.
    cmp w4, #0
    add w4, w4, #1
    csel w4, wzr, w4, eq
    mov w6, #256
    sub w6, w6, w4
    dup v16.8h, w6
    dup v17.8h, w4
    dup v0.4s, w3
    ushll v6.8h, v0.8b, #0
    ushll2 v7.8h, v0.16b, #0
    mul v6.8h, v6.8h, v17.8h
    mul v7.8h, v7.8h, v17.8h
    movi v20.4s, #0xff, msl #16
    cmp w5, #255
    b.eq .Lsurface_opaque
    add w5, w5, #1
    mov w6, #256
    sub w6, w6, w5
    dup v18.8h, w5
    dup v19.8h, w6
.Lsurface_mix:
    ldr q0, [x1], #16
    ldr q1, [x0]
    ushll v2.8h, v0.8b, #0
    ushll2 v3.8h, v0.16b, #0
    mul v2.8h, v2.8h, v16.8h
    mul v3.8h, v3.8h, v16.8h
    add v2.8h, v2.8h, v6.8h
    add v3.8h, v3.8h, v7.8h
    ushr v2.8h, v2.8h, #8
    ushr v3.8h, v3.8h, #8
    mul v2.8h, v2.8h, v18.8h
    mul v3.8h, v3.8h, v18.8h
    ushll v4.8h, v1.8b, #0
    ushll2 v5.8h, v1.16b, #0
    mla v2.8h, v4.8h, v19.8h
    mla v3.8h, v5.8h, v19.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v20.16b
    str q0, [x0], #16
    subs x2, x2, #1
    b.ne .Lsurface_mix
    b .Lsurface_clear
.Lsurface_opaque:
    ldr q0, [x1], #16
    ushll v2.8h, v0.8b, #0
    ushll2 v3.8h, v0.16b, #0
    mul v2.8h, v2.8h, v16.8h
    mul v3.8h, v3.8h, v16.8h
    add v2.8h, v2.8h, v6.8h
    add v3.8h, v3.8h, v7.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v20.16b
    str q0, [x0], #16
    subs x2, x2, #1
    b.ne .Lsurface_opaque
.Lsurface_clear:
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v6.16b, #0
    movi v7.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    movi v20.16b, #0
    ret
.size ogen_blend_surface, .-ogen_blend_surface

.balign 16
.global ogen_wallpaper
.type ogen_wallpaper, %function
ogen_wallpaper:
    add w4, w4, #1
    mov w6, #256
    sub w6, w6, w4
    dup v16.16b, w6
    dup v17.16b, w4
    dup v18.8h, w5
    movi v19.4s, #0xff, msl #16
    cmp w5, #256
    b.eq .Lwallpaper_filter
.Lwallpaper:
    ldr q0, [x1], #16
    ldr q1, [x2], #16
    umull v2.8h, v0.8b, v16.8b
    umlal v2.8h, v1.8b, v17.8b
    umull2 v3.8h, v0.16b, v16.16b
    umlal2 v3.8h, v1.16b, v17.16b
    ushr v2.8h, v2.8h, #8
    ushr v3.8h, v3.8h, #8
    mul v2.8h, v2.8h, v18.8h
    mul v3.8h, v3.8h, v18.8h
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v19.16b
    str q0, [x0], #16
    subs x3, x3, #1
    b.ne .Lwallpaper
    b .Lwallpaper_clear
.Lwallpaper_filter:
    // Opaque filtered surfaces have no darkening stage. Keep the exact
    // interpolation while avoiding the identity multiply on every channel.
    ldr q0, [x1], #16
    ldr q1, [x2], #16
    umull v2.8h, v0.8b, v16.8b
    umlal v2.8h, v1.8b, v17.8b
    umull2 v3.8h, v0.16b, v16.16b
    umlal2 v3.8h, v1.16b, v17.16b
    shrn v0.8b, v2.8h, #8
    shrn2 v0.16b, v3.8h, #8
    and v0.16b, v0.16b, v19.16b
    str q0, [x0], #16
    subs x3, x3, #1
    b.ne .Lwallpaper_filter
.Lwallpaper_clear:
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    movi v19.16b, #0
    ret
.size ogen_wallpaper, .-ogen_wallpaper
