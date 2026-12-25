// SysV x86-64, integer SSE2 only. The caller admits complete groups, owns
// the private vector bank, and restores CR0 before returning to other work.
// xmm0=a, xmm1=b. Complementary weights keep each rounded sum below 65536.
.macro ogen_mix weight
    movdqa xmm2, xmm0
    movdqa xmm3, xmm1
    pand xmm0, xmm6
    pand xmm1, xmm6
    psrlw xmm2, 8
    psrlw xmm3, 8
    psubw xmm1, xmm0
    psubw xmm3, xmm2
    pmullw xmm1, \weight
    pmullw xmm3, \weight
    psllw xmm0, 8
    psllw xmm2, 8
    paddw xmm0, xmm4
    paddw xmm2, xmm4
    paddw xmm0, xmm1
    paddw xmm2, xmm3
    psrlw xmm0, 8
    pand xmm2, xmm7
    por xmm0, xmm2
.endm
.macro ogen_masks
    movdqa xmm6, [rip + .Lrb]
    movdqa xmm7, [rip + .Lgreen]
.endm
.text
.global ogen_x86_vertical
.type ogen_x86_vertical,@function
ogen_x86_vertical: // top, bottom, output, four-pixel blocks, fraction
    cmp r8d, 128
    je .Laverage
    ogen_masks
    movdqa xmm4, [rip + .Lround]
    movd xmm5, r8d
    pshuflw xmm5, xmm5, 0
    pshufd xmm5, xmm5, 0
.Lvertical:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rsi]
    ogen_mix xmm5
    movdqu [rdx], xmm0
    add rdi, 16
    add rsi, 16
    add rdx, 16
    dec rcx
    jnz .Lvertical
    ret
// pavgb implements (a+b+1)/2 in each channel, exactly the Q8 midpoint.
.Laverage:
    movdqa xmm2, [rip + .Lrgb]
.Laverage_loop:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rsi]
    pavgb xmm0, xmm1
    pand xmm0, xmm2
    movdqu [rdx], xmm0
    add rdi, 16
    add rsi, 16
    add rdx, 16
    dec rcx
    jnz .Laverage_loop
    ret
.size ogen_x86_vertical, .-ogen_x86_vertical

.global ogen_x86_horizontal
.type ogen_x86_horizontal,@function
ogen_x86_horizontal: // source starts one before group, output, twelve-pixel blocks
    ogen_masks
    movdqa xmm4, [rip + .Lround]
    movdqa xmm8, [rip + .Lphase0]
    movdqa xmm9, [rip + .Lphase1]
    movdqa xmm10, [rip + .Lphase2]
.macro ogen_four input, output, lanes, weight
    movdqu xmm0, [rdi + \input]
    movdqu xmm1, [rdi + \input + 4]
    pshufd xmm0, xmm0, \lanes
    pshufd xmm1, xmm1, \lanes
    ogen_mix \weight
    movdqu [rsi + \output], xmm0
.endm
.Lhorizontal:
    ogen_four 0, 0, 0xa4, xmm8
    ogen_four 12, 16, 0x94, xmm9
    ogen_four 24, 32, 0x90, xmm10
    add rdi, 32
    add rsi, 48
    dec rdx
    jnz .Lhorizontal
    ret
.size ogen_x86_horizontal, .-ogen_x86_horizontal

// Constant foreground: hoist its weighted RGB lanes outside the row.
.global ogen_x86_tint
.type ogen_x86_tint,@function
ogen_x86_tint: // source, output, blocks, color, tint weight, opacity weight
    ogen_masks
    movd xmm3, ecx
    pshufd xmm3, xmm3, 0
    movd xmm5, r8d
    pshuflw xmm5, xmm5, 0
    pshufd xmm5, xmm5, 0
    movdqa xmm4, xmm3
    pand xmm3, xmm6
    psrlw xmm4, 8
    pmullw xmm3, xmm5
    pmullw xmm4, xmm5
    movdqa xmm2, [rip + .Lone]
    psubw xmm2, xmm5
.macro ogen_tint_lanes
    movdqu xmm0, [rdi]
    movdqa xmm1, xmm0
    pand xmm0, xmm6
    psrlw xmm1, 8
    pmullw xmm0, xmm2
    pmullw xmm1, xmm2
    paddw xmm0, xmm3
    paddw xmm1, xmm4
.endm
    cmp r9d, 256
    jne .Ltranslucent
.Ltint:
    ogen_tint_lanes
    psrlw xmm0, 8
    pand xmm1, xmm7
    por xmm0, xmm1
    movdqu [rsi], xmm0
    add rdi, 16
    add rsi, 16
    dec rdx
    jnz .Ltint
    ret
.Ltranslucent:
    movd xmm8, r9d
    pshuflw xmm8, xmm8, 0
    pshufd xmm8, xmm8, 0
    movdqa xmm9, [rip + .Lone]
    psubw xmm9, xmm8
.Ltranslucent_loop:
    ogen_tint_lanes
    // Narrow the tint first, then apply independent destination coverage.
    psrlw xmm0, 8
    psrlw xmm1, 8
    movdqu xmm10, [rsi]
    movdqa xmm11, xmm10
    pand xmm10, xmm6
    psrlw xmm11, 8
    pmullw xmm10, xmm9
    pmullw xmm11, xmm9
    pmullw xmm0, xmm8
    pmullw xmm1, xmm8
    paddw xmm0, xmm10
    paddw xmm1, xmm11
    psrlw xmm0, 8
    pand xmm1, xmm7
    por xmm0, xmm1
    movdqu [rsi], xmm0
    add rdi, 16
    add rsi, 16
    dec rdx
    jnz .Ltranslucent_loop
    ret
.size ogen_x86_tint, .-ogen_x86_tint

.global ogen_x86_wallpaper
.type ogen_x86_wallpaper,@function
ogen_x86_wallpaper: // sharp, frost, output, blocks, foreground weight, dark factor
    ogen_masks
    pxor xmm4, xmm4
    movd xmm5, r8d
    pshuflw xmm5, xmm5, 0
    pshufd xmm5, xmm5, 0
    cmp r9d, 256
    je .Lwallpaper_unshaded
    movd xmm8, r9d
    pshuflw xmm8, xmm8, 0
    pshufd xmm8, xmm8, 0
.Lwallpaper:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rsi]
    ogen_mix xmm5
    movdqa xmm1, xmm0
    pand xmm0, xmm6
    psrlw xmm1, 8
    pmullw xmm0, xmm8
    pmullw xmm1, xmm8
    psrlw xmm0, 8
    pand xmm1, xmm7
    por xmm0, xmm1
    movdqu [rdx], xmm0
    add rdi, 16
    add rsi, 16
    add rdx, 16
    dec rcx
    jnz .Lwallpaper
    ret
.Lwallpaper_unshaded:
    movdqu xmm0, [rdi]
    movdqu xmm1, [rsi]
    ogen_mix xmm5
    movdqu [rdx], xmm0
    add rdi, 16
    add rsi, 16
    add rdx, 16
    dec rcx
    jnz .Lwallpaper_unshaded
    ret
.size ogen_x86_wallpaper, .-ogen_x86_wallpaper
.section .rodata
.p2align 4
.Lone:    .short 256,256,256,256,256,256,256,256
.Lrgb:    .long 0xffffff,0xffffff,0xffffff,0xffffff
.Lrb:     .short 255,255,255,255,255,255,255,255
.Lgreen:  .long 0xff00,0xff00,0xff00,0xff00
.Lround:  .short 128,128,128,128,128,128,128,128
.Lphase0: .short 213,213,128,128,42,42,213,213
.Lphase1: .short 128,128,42,42,213,213,128,128
.Lphase2: .short 42,42,213,213,128,128,42,42

.text
// Only legacy SSE2 integer instructions are admitted; neither x87, MXCSR,
// nor upper AVX lanes are modified. The save slot is private and 16-aligned.
.global ogen_x86_clear_pixels
.type ogen_x86_clear_pixels,@function
ogen_x86_clear_pixels:
.irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    pxor xmm\n, xmm\n
.endr
    ret
.size ogen_x86_clear_pixels, .-ogen_x86_clear_pixels

.global ogen_x86_save_pixels
.type ogen_x86_save_pixels,@function
ogen_x86_save_pixels:
.irp n,0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    movdqa [rdi + 16 * \n], xmm\n
.endr
    jmp ogen_x86_clear_pixels
.size ogen_x86_save_pixels, .-ogen_x86_save_pixels

.global ogen_x86_restore_pixels
.type ogen_x86_restore_pixels,@function
ogen_x86_restore_pixels:
    pxor xmm0, xmm0
.irp n,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
    movdqa xmm\n, [rdi + 16 * \n]
    movdqa [rdi + 16 * \n], xmm0
.endr
    movdqa xmm0, [rdi]
    mov qword ptr [rdi], 0
    mov qword ptr [rdi + 8], 0
    ret
.size ogen_x86_restore_pixels, .-ogen_x86_restore_pixels
