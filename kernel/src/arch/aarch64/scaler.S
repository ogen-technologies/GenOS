// Explicit integer NEON, callable only inside an IRQ-masked EL1 SimdScope.
// x0..x5, v0..v5, v16..v24 are caller saved. Never use v8..v15.
.arch armv8-a+simd
.section .text.ogen_scale, "ax"
.balign 16
.global ogen_scale_8_5
.type ogen_scale_8_5, %function
ogen_scale_8_5:
    adr x3, .Lscale_tables
    ld1 {v16.16b, v17.16b, v18.16b, v19.16b}, [x3], #64
    ld1 {v20.16b, v21.16b, v22.16b, v23.16b}, [x3]
    movi v24.4s, #0xff, msl #16
.Lscale_horizontal:
    ld1 {v0.16b, v1.16b}, [x0]
    tbl v2.16b, {v0.16b, v1.16b}, v16.16b
    tbl v3.16b, {v0.16b, v1.16b}, v17.16b
    umull v4.8h, v2.8b, v19.8b
    umlal v4.8h, v3.8b, v18.8b
    umull2 v5.8h, v2.16b, v19.16b
    umlal2 v5.8h, v3.16b, v18.16b
    rshrn v2.8b, v4.8h, #8
    rshrn2 v2.16b, v5.8h, #8
    and v2.16b, v2.16b, v24.16b
    str q2, [x1], #16
    tbl v2.16b, {v0.16b, v1.16b}, v20.16b
    tbl v3.16b, {v0.16b, v1.16b}, v21.16b
    umull v4.8h, v2.8b, v23.8b
    umlal v4.8h, v3.8b, v22.8b
    umull2 v5.8h, v2.16b, v23.16b
    umlal2 v5.8h, v3.16b, v22.16b
    rshrn v2.8b, v4.8h, #8
    rshrn2 v2.16b, v5.8h, #8
    and v2.16b, v2.16b, v24.16b
    str q2, [x1], #16
    add x0, x0, #20
    subs x2, x2, #1
    b.ne .Lscale_horizontal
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
    movi v21.16b, #0
    movi v22.16b, #0
    movi v23.16b, #0
    movi v24.16b, #0
    ret
.size ogen_scale_8_5, .-ogen_scale_8_5

.balign 16
.global ogen_scale_vertical
.type ogen_scale_vertical, %function
ogen_scale_vertical:
    mov w5, #256
    sub w5, w5, w4
    dup v16.16b, w4
    dup v17.16b, w5
    movi v18.4s, #0xff, msl #16
.Lscale_vertical:
    ld1 {v0.16b, v1.16b}, [x0], #32
    ld1 {v2.16b, v3.16b}, [x1], #32
    umull v4.8h, v0.8b, v17.8b
    umlal v4.8h, v2.8b, v16.8b
    umull2 v5.8h, v0.16b, v17.16b
    umlal2 v5.8h, v2.16b, v16.16b
    rshrn v0.8b, v4.8h, #8
    rshrn2 v0.16b, v5.8h, #8
    and v0.16b, v0.16b, v18.16b
    umull v4.8h, v1.8b, v17.8b
    umlal v4.8h, v3.8b, v16.8b
    umull2 v5.8h, v1.16b, v17.16b
    umlal2 v5.8h, v3.16b, v16.16b
    rshrn v1.8b, v4.8h, #8
    rshrn2 v1.16b, v5.8h, #8
    and v1.16b, v1.16b, v18.16b
    st1 {v0.16b, v1.16b}, [x2], #32
    subs x3, x3, #1
    b.ne .Lscale_vertical
    movi v0.16b, #0
    movi v1.16b, #0
    movi v2.16b, #0
    movi v3.16b, #0
    movi v4.16b, #0
    movi v5.16b, #0
    movi v16.16b, #0
    movi v17.16b, #0
    movi v18.16b, #0
    ret
.size ogen_scale_vertical, .-ogen_scale_vertical

.balign 16
.Lscale_tables:
    .byte 0,1,2,3,4,5,6,7,8,9,10,11,8,9,10,11
    .byte 4,5,6,7,8,9,10,11,12,13,14,15,12,13,14,15
    .byte 208,208,208,208,112,112,112,112,16,16,16,16,176,176,176,176
    .byte 48,48,48,48,144,144,144,144,240,240,240,240,80,80,80,80
    .byte 12,13,14,15,12,13,14,15,16,17,18,19,20,21,22,23
    .byte 16,17,18,19,16,17,18,19,20,21,22,23,24,25,26,27
    .byte 80,80,80,80,240,240,240,240,144,144,144,144,48,48,48,48
    .byte 176,176,176,176,16,16,16,16,112,112,112,112,208,208,208,208
