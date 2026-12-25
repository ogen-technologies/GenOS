// x86-64 CPU entry, interrupt frames and checked software syscall gate.
.section .text.boot,"ax"
.global _start
_start:
 cli
 leaq __stack_top(%rip), %rsp
 xorq %rbp,%rbp
 movq %rdi,%r12
 call x86_tables
 movq %r12,%rdi
 call kernel_main
1: cli
 hlt
 jmp 1b

// SysV callee-saved state belongs to the synchronous Background invocation.
.global enter_user
enter_user:
 pushq %rbp
 pushq %rbx
 pushq %r12
 pushq %r13
 pushq %r14
 pushq %r15
 movq %rdi,%r12
 leaq -8(%rsi),%r13
 movq $0,(%r13)
 movq %rdx,%r14
 movq %rcx,%r15
 movq %rsp,USER_RETURN_SP(%rip)
 movq %rsp,%rdi
 subq $8,%rsp
 call x86_user_stack
 addq $8,%rsp
 pushq $0x1b
 pushq %r13
 pushq $0x202
 pushq $0x23
 pushq %r12
 movq %r14,%rdi
 movq %r15,%rsi
 // The user entry receives only its two public ABI arguments. Never inherit
 // supervisor temporaries, frame pointers or allocator addresses.
 xorq %rax,%rax
 xorq %rbx,%rbx
 xorq %rbp,%rbp
 xorq %rcx,%rcx
 xorq %rdx,%rdx
 xorq %r8,%r8
 xorq %r9,%r9
 xorq %r10,%r10
 xorq %r11,%r11
 xorq %r12,%r12
 xorq %r13,%r13
 xorq %r14,%r14
 xorq %r15,%r15
 iretq
.if OGEN_INFERENCE
// A distinct supervisor continuation; legacy USER_RETURN_SP is untouched.
.global enter_inference
enter_inference:
 pushq %rbp
 pushq %rbx
 pushq %r12
 pushq %r13
 pushq %r14
 pushq %r15
 movq %rdi,%r12
 movq %rsp,INFERENCE_RETURN_SP(%rip)
 movq %rsp,INFERENCE_KERNEL_SP(%rip)
 movq %rsp,%rdi
 subq $8,%rsp
 call x86_user_stack
 addq $8,%rsp
 movq %r12,%rsp
 jmp x86_restore
.global inference_syscall
inference_syscall:
 movq %rsp,INFERENCE_USER_SP(%rip)
 cmpq $0,INFERENCE_RETURN_SP(%rip)
 je 2f
 movq INFERENCE_KERNEL_SP(%rip),%rsp
 jmp 3f
2:
 // A legacy process must be rejected on its own live supervisor stack. Never
 // let an unowned SYSCALL scribble on an earlier capsule continuation.
 movq USER_RETURN_SP(%rip),%rsp
3:
 pushq $0x1b
 pushq INFERENCE_USER_SP(%rip)
 pushq %r11
 pushq $0x23
 pushq %rcx
 pushq $0
 pushq $130
 jmp x86_common
.endif
.global scheduler_yield
scheduler_yield:
 int $129
 ret
.global x86_vector_0
x86_vector_0:
 pushq $0
 pushq $0
 jmp x86_common
.global x86_vector_1
x86_vector_1:
 pushq $0
 pushq $1
 jmp x86_common
.global x86_vector_2
x86_vector_2:
 pushq $0
 pushq $2
 jmp x86_common
.global x86_vector_3
x86_vector_3:
 pushq $0
 pushq $3
 jmp x86_common
.global x86_vector_4
x86_vector_4:
 pushq $0
 pushq $4
 jmp x86_common
.global x86_vector_5
x86_vector_5:
 pushq $0
 pushq $5
 jmp x86_common
.global x86_vector_6
x86_vector_6:
 pushq $0
 pushq $6
 jmp x86_common
.global x86_vector_7
x86_vector_7:
 pushq $0
 pushq $7
 jmp x86_common
.global x86_vector_8
x86_vector_8:
 pushq $8
 jmp x86_common
.global x86_vector_9
x86_vector_9:
 pushq $0
 pushq $9
 jmp x86_common
.global x86_vector_10
x86_vector_10:
 pushq $10
 jmp x86_common
.global x86_vector_11
x86_vector_11:
 pushq $11
 jmp x86_common
.global x86_vector_12
x86_vector_12:
 pushq $12
 jmp x86_common
.global x86_vector_13
x86_vector_13:
 pushq $13
 jmp x86_common
.global x86_vector_14
x86_vector_14:
 pushq $14
 jmp x86_common
.global x86_vector_15
x86_vector_15:
 pushq $0
 pushq $15
 jmp x86_common
.global x86_vector_16
x86_vector_16:
 pushq $0
 pushq $16
 jmp x86_common
.global x86_vector_17
x86_vector_17:
 pushq $17
 jmp x86_common
.global x86_vector_18
x86_vector_18:
 pushq $0
 pushq $18
 jmp x86_common
.global x86_vector_19
x86_vector_19:
 pushq $0
 pushq $19
 jmp x86_common
.global x86_vector_20
x86_vector_20:
 pushq $0
 pushq $20
 jmp x86_common
.global x86_vector_21
x86_vector_21:
 pushq $21
 jmp x86_common
.global x86_vector_22
x86_vector_22:
 pushq $0
 pushq $22
 jmp x86_common
.global x86_vector_23
x86_vector_23:
 pushq $0
 pushq $23
 jmp x86_common
.global x86_vector_24
x86_vector_24:
 pushq $0
 pushq $24
 jmp x86_common
.global x86_vector_25
x86_vector_25:
 pushq $0
 pushq $25
 jmp x86_common
.global x86_vector_26
x86_vector_26:
 pushq $0
 pushq $26
 jmp x86_common
.global x86_vector_27
x86_vector_27:
 pushq $0
 pushq $27
 jmp x86_common
.global x86_vector_28
x86_vector_28:
 pushq $0
 pushq $28
 jmp x86_common
.global x86_vector_29
x86_vector_29:
 pushq $29
 jmp x86_common
.global x86_vector_30
x86_vector_30:
 pushq $30
 jmp x86_common
.global x86_vector_31
x86_vector_31:
 pushq $0
 pushq $31
 jmp x86_common
.global x86_vector_32
x86_vector_32:
 pushq $0
 pushq $32
 jmp x86_common
.global x86_vector_33
x86_vector_33:
 pushq $0
 pushq $33
 jmp x86_common
.global x86_vector_34
x86_vector_34:
 pushq $0
 pushq $34
 jmp x86_common
.global x86_vector_35
x86_vector_35:
 pushq $0
 pushq $35
 jmp x86_common
.global x86_vector_36
x86_vector_36:
 pushq $0
 pushq $36
 jmp x86_common
.global x86_vector_37
x86_vector_37:
 pushq $0
 pushq $37
 jmp x86_common
.global x86_vector_38
x86_vector_38:
 pushq $0
 pushq $38
 jmp x86_common
.global x86_vector_39
x86_vector_39:
 pushq $0
 pushq $39
 jmp x86_common
.global x86_vector_40
x86_vector_40:
 pushq $0
 pushq $40
 jmp x86_common
.global x86_vector_41
x86_vector_41:
 pushq $0
 pushq $41
 jmp x86_common
.global x86_vector_42
x86_vector_42:
 pushq $0
 pushq $42
 jmp x86_common
.global x86_vector_43
x86_vector_43:
 pushq $0
 pushq $43
 jmp x86_common
.global x86_vector_44
x86_vector_44:
 pushq $0
 pushq $44
 jmp x86_common
.global x86_vector_45
x86_vector_45:
 pushq $0
 pushq $45
 jmp x86_common
.global x86_vector_46
x86_vector_46:
 pushq $0
 pushq $46
 jmp x86_common
.global x86_vector_47
x86_vector_47:
 pushq $0
 pushq $47
 jmp x86_common
.global x86_vector_48
x86_vector_48:
 pushq $0
 pushq $48
 jmp x86_common
.global x86_vector_49
x86_vector_49:
 pushq $0
 pushq $49
 jmp x86_common
.global x86_vector_50
x86_vector_50:
 pushq $0
 pushq $50
 jmp x86_common
.global x86_vector_51
x86_vector_51:
 pushq $0
 pushq $51
 jmp x86_common
.global x86_vector_52
x86_vector_52:
 pushq $0
 pushq $52
 jmp x86_common
.global x86_vector_53
x86_vector_53:
 pushq $0
 pushq $53
 jmp x86_common
.global x86_vector_54
x86_vector_54:
 pushq $0
 pushq $54
 jmp x86_common
.global x86_vector_55
x86_vector_55:
 pushq $0
 pushq $55
 jmp x86_common
.global x86_vector_56
x86_vector_56:
 pushq $0
 pushq $56
 jmp x86_common
.global x86_vector_57
x86_vector_57:
 pushq $0
 pushq $57
 jmp x86_common
.global x86_vector_58
x86_vector_58:
 pushq $0
 pushq $58
 jmp x86_common
.global x86_vector_59
x86_vector_59:
 pushq $0
 pushq $59
 jmp x86_common
.global x86_vector_60
x86_vector_60:
 pushq $0
 pushq $60
 jmp x86_common
.global x86_vector_61
x86_vector_61:
 pushq $0
 pushq $61
 jmp x86_common
.global x86_vector_62
x86_vector_62:
 pushq $0
 pushq $62
 jmp x86_common
.global x86_vector_63
x86_vector_63:
 pushq $0
 pushq $63
 jmp x86_common
.global x86_vector_64
x86_vector_64:
 pushq $0
 pushq $64
 jmp x86_common
.global x86_vector_65
x86_vector_65:
 pushq $0
 pushq $65
 jmp x86_common
.global x86_vector_66
x86_vector_66:
 pushq $0
 pushq $66
 jmp x86_common
.global x86_vector_67
x86_vector_67:
 pushq $0
 pushq $67
 jmp x86_common
.global x86_vector_68
x86_vector_68:
 pushq $0
 pushq $68
 jmp x86_common
.global x86_vector_69
x86_vector_69:
 pushq $0
 pushq $69
 jmp x86_common
.global x86_vector_70
x86_vector_70:
 pushq $0
 pushq $70
 jmp x86_common
.global x86_vector_71
x86_vector_71:
 pushq $0
 pushq $71
 jmp x86_common
.global x86_vector_72
x86_vector_72:
 pushq $0
 pushq $72
 jmp x86_common
.global x86_vector_73
x86_vector_73:
 pushq $0
 pushq $73
 jmp x86_common
.global x86_vector_74
x86_vector_74:
 pushq $0
 pushq $74
 jmp x86_common
.global x86_vector_75
x86_vector_75:
 pushq $0
 pushq $75
 jmp x86_common
.global x86_vector_76
x86_vector_76:
 pushq $0
 pushq $76
 jmp x86_common
.global x86_vector_77
x86_vector_77:
 pushq $0
 pushq $77
 jmp x86_common
.global x86_vector_78
x86_vector_78:
 pushq $0
 pushq $78
 jmp x86_common
.global x86_vector_79
x86_vector_79:
 pushq $0
 pushq $79
 jmp x86_common
.global x86_vector_80
x86_vector_80:
 pushq $0
 pushq $80
 jmp x86_common
.global x86_vector_81
x86_vector_81:
 pushq $0
 pushq $81
 jmp x86_common
.global x86_vector_82
x86_vector_82:
 pushq $0
 pushq $82
 jmp x86_common
.global x86_vector_83
x86_vector_83:
 pushq $0
 pushq $83
 jmp x86_common
.global x86_vector_84
x86_vector_84:
 pushq $0
 pushq $84
 jmp x86_common
.global x86_vector_85
x86_vector_85:
 pushq $0
 pushq $85
 jmp x86_common
.global x86_vector_86
x86_vector_86:
 pushq $0
 pushq $86
 jmp x86_common
.global x86_vector_87
x86_vector_87:
 pushq $0
 pushq $87
 jmp x86_common
.global x86_vector_88
x86_vector_88:
 pushq $0
 pushq $88
 jmp x86_common
.global x86_vector_89
x86_vector_89:
 pushq $0
 pushq $89
 jmp x86_common
.global x86_vector_90
x86_vector_90:
 pushq $0
 pushq $90
 jmp x86_common
.global x86_vector_91
x86_vector_91:
 pushq $0
 pushq $91
 jmp x86_common
.global x86_vector_92
x86_vector_92:
 pushq $0
 pushq $92
 jmp x86_common
.global x86_vector_93
x86_vector_93:
 pushq $0
 pushq $93
 jmp x86_common
.global x86_vector_94
x86_vector_94:
 pushq $0
 pushq $94
 jmp x86_common
.global x86_vector_95
x86_vector_95:
 pushq $0
 pushq $95
 jmp x86_common
.global x86_vector_96
x86_vector_96:
 pushq $0
 pushq $96
 jmp x86_common
.global x86_vector_97
x86_vector_97:
 pushq $0
 pushq $97
 jmp x86_common
.global x86_vector_98
x86_vector_98:
 pushq $0
 pushq $98
 jmp x86_common
.global x86_vector_99
x86_vector_99:
 pushq $0
 pushq $99
 jmp x86_common
.global x86_vector_100
x86_vector_100:
 pushq $0
 pushq $100
 jmp x86_common
.global x86_vector_101
x86_vector_101:
 pushq $0
 pushq $101
 jmp x86_common
.global x86_vector_102
x86_vector_102:
 pushq $0
 pushq $102
 jmp x86_common
.global x86_vector_103
x86_vector_103:
 pushq $0
 pushq $103
 jmp x86_common
.global x86_vector_104
x86_vector_104:
 pushq $0
 pushq $104
 jmp x86_common
.global x86_vector_105
x86_vector_105:
 pushq $0
 pushq $105
 jmp x86_common
.global x86_vector_106
x86_vector_106:
 pushq $0
 pushq $106
 jmp x86_common
.global x86_vector_107
x86_vector_107:
 pushq $0
 pushq $107
 jmp x86_common
.global x86_vector_108
x86_vector_108:
 pushq $0
 pushq $108
 jmp x86_common
.global x86_vector_109
x86_vector_109:
 pushq $0
 pushq $109
 jmp x86_common
.global x86_vector_110
x86_vector_110:
 pushq $0
 pushq $110
 jmp x86_common
.global x86_vector_111
x86_vector_111:
 pushq $0
 pushq $111
 jmp x86_common
.global x86_vector_112
x86_vector_112:
 pushq $0
 pushq $112
 jmp x86_common
.global x86_vector_113
x86_vector_113:
 pushq $0
 pushq $113
 jmp x86_common
.global x86_vector_114
x86_vector_114:
 pushq $0
 pushq $114
 jmp x86_common
.global x86_vector_115
x86_vector_115:
 pushq $0
 pushq $115
 jmp x86_common
.global x86_vector_116
x86_vector_116:
 pushq $0
 pushq $116
 jmp x86_common
.global x86_vector_117
x86_vector_117:
 pushq $0
 pushq $117
 jmp x86_common
.global x86_vector_118
x86_vector_118:
 pushq $0
 pushq $118
 jmp x86_common
.global x86_vector_119
x86_vector_119:
 pushq $0
 pushq $119
 jmp x86_common
.global x86_vector_120
x86_vector_120:
 pushq $0
 pushq $120
 jmp x86_common
.global x86_vector_121
x86_vector_121:
 pushq $0
 pushq $121
 jmp x86_common
.global x86_vector_122
x86_vector_122:
 pushq $0
 pushq $122
 jmp x86_common
.global x86_vector_123
x86_vector_123:
 pushq $0
 pushq $123
 jmp x86_common
.global x86_vector_124
x86_vector_124:
 pushq $0
 pushq $124
 jmp x86_common
.global x86_vector_125
x86_vector_125:
 pushq $0
 pushq $125
 jmp x86_common
.global x86_vector_126
x86_vector_126:
 pushq $0
 pushq $126
 jmp x86_common
.global x86_vector_127
x86_vector_127:
 pushq $0
 pushq $127
 jmp x86_common
.global x86_vector_128
x86_vector_128:
 pushq $0
 pushq $128
 jmp x86_common
.global x86_vector_129
x86_vector_129:
 pushq $0
 pushq $129
 jmp x86_common
.global x86_vector_130
x86_vector_130:
 pushq $0
 pushq $130
 jmp x86_common
.global x86_vector_131
x86_vector_131:
 pushq $0
 pushq $131
 jmp x86_common
.global x86_vector_132
x86_vector_132:
 pushq $0
 pushq $132
 jmp x86_common
.global x86_vector_133
x86_vector_133:
 pushq $0
 pushq $133
 jmp x86_common
.global x86_vector_134
x86_vector_134:
 pushq $0
 pushq $134
 jmp x86_common
.global x86_vector_135
x86_vector_135:
 pushq $0
 pushq $135
 jmp x86_common
.global x86_vector_136
x86_vector_136:
 pushq $0
 pushq $136
 jmp x86_common
.global x86_vector_137
x86_vector_137:
 pushq $0
 pushq $137
 jmp x86_common
.global x86_vector_138
x86_vector_138:
 pushq $0
 pushq $138
 jmp x86_common
.global x86_vector_139
x86_vector_139:
 pushq $0
 pushq $139
 jmp x86_common
.global x86_vector_140
x86_vector_140:
 pushq $0
 pushq $140
 jmp x86_common
.global x86_vector_141
x86_vector_141:
 pushq $0
 pushq $141
 jmp x86_common
.global x86_vector_142
x86_vector_142:
 pushq $0
 pushq $142
 jmp x86_common
.global x86_vector_143
x86_vector_143:
 pushq $0
 pushq $143
 jmp x86_common
.global x86_vector_144
x86_vector_144:
 pushq $0
 pushq $144
 jmp x86_common
.global x86_vector_145
x86_vector_145:
 pushq $0
 pushq $145
 jmp x86_common
.global x86_vector_146
x86_vector_146:
 pushq $0
 pushq $146
 jmp x86_common
.global x86_vector_147
x86_vector_147:
 pushq $0
 pushq $147
 jmp x86_common
.global x86_vector_148
x86_vector_148:
 pushq $0
 pushq $148
 jmp x86_common
.global x86_vector_149
x86_vector_149:
 pushq $0
 pushq $149
 jmp x86_common
.global x86_vector_150
x86_vector_150:
 pushq $0
 pushq $150
 jmp x86_common
.global x86_vector_151
x86_vector_151:
 pushq $0
 pushq $151
 jmp x86_common
.global x86_vector_152
x86_vector_152:
 pushq $0
 pushq $152
 jmp x86_common
.global x86_vector_153
x86_vector_153:
 pushq $0
 pushq $153
 jmp x86_common
.global x86_vector_154
x86_vector_154:
 pushq $0
 pushq $154
 jmp x86_common
.global x86_vector_155
x86_vector_155:
 pushq $0
 pushq $155
 jmp x86_common
.global x86_vector_156
x86_vector_156:
 pushq $0
 pushq $156
 jmp x86_common
.global x86_vector_157
x86_vector_157:
 pushq $0
 pushq $157
 jmp x86_common
.global x86_vector_158
x86_vector_158:
 pushq $0
 pushq $158
 jmp x86_common
.global x86_vector_159
x86_vector_159:
 pushq $0
 pushq $159
 jmp x86_common
.global x86_vector_160
x86_vector_160:
 pushq $0
 pushq $160
 jmp x86_common
.global x86_vector_161
x86_vector_161:
 pushq $0
 pushq $161
 jmp x86_common
.global x86_vector_162
x86_vector_162:
 pushq $0
 pushq $162
 jmp x86_common
.global x86_vector_163
x86_vector_163:
 pushq $0
 pushq $163
 jmp x86_common
.global x86_vector_164
x86_vector_164:
 pushq $0
 pushq $164
 jmp x86_common
.global x86_vector_165
x86_vector_165:
 pushq $0
 pushq $165
 jmp x86_common
.global x86_vector_166
x86_vector_166:
 pushq $0
 pushq $166
 jmp x86_common
.global x86_vector_167
x86_vector_167:
 pushq $0
 pushq $167
 jmp x86_common
.global x86_vector_168
x86_vector_168:
 pushq $0
 pushq $168
 jmp x86_common
.global x86_vector_169
x86_vector_169:
 pushq $0
 pushq $169
 jmp x86_common
.global x86_vector_170
x86_vector_170:
 pushq $0
 pushq $170
 jmp x86_common
.global x86_vector_171
x86_vector_171:
 pushq $0
 pushq $171
 jmp x86_common
.global x86_vector_172
x86_vector_172:
 pushq $0
 pushq $172
 jmp x86_common
.global x86_vector_173
x86_vector_173:
 pushq $0
 pushq $173
 jmp x86_common
.global x86_vector_174
x86_vector_174:
 pushq $0
 pushq $174
 jmp x86_common
.global x86_vector_175
x86_vector_175:
 pushq $0
 pushq $175
 jmp x86_common
.global x86_vector_176
x86_vector_176:
 pushq $0
 pushq $176
 jmp x86_common
.global x86_vector_177
x86_vector_177:
 pushq $0
 pushq $177
 jmp x86_common
.global x86_vector_178
x86_vector_178:
 pushq $0
 pushq $178
 jmp x86_common
.global x86_vector_179
x86_vector_179:
 pushq $0
 pushq $179
 jmp x86_common
.global x86_vector_180
x86_vector_180:
 pushq $0
 pushq $180
 jmp x86_common
.global x86_vector_181
x86_vector_181:
 pushq $0
 pushq $181
 jmp x86_common
.global x86_vector_182
x86_vector_182:
 pushq $0
 pushq $182
 jmp x86_common
.global x86_vector_183
x86_vector_183:
 pushq $0
 pushq $183
 jmp x86_common
.global x86_vector_184
x86_vector_184:
 pushq $0
 pushq $184
 jmp x86_common
.global x86_vector_185
x86_vector_185:
 pushq $0
 pushq $185
 jmp x86_common
.global x86_vector_186
x86_vector_186:
 pushq $0
 pushq $186
 jmp x86_common
.global x86_vector_187
x86_vector_187:
 pushq $0
 pushq $187
 jmp x86_common
.global x86_vector_188
x86_vector_188:
 pushq $0
 pushq $188
 jmp x86_common
.global x86_vector_189
x86_vector_189:
 pushq $0
 pushq $189
 jmp x86_common
.global x86_vector_190
x86_vector_190:
 pushq $0
 pushq $190
 jmp x86_common
.global x86_vector_191
x86_vector_191:
 pushq $0
 pushq $191
 jmp x86_common
.global x86_vector_192
x86_vector_192:
 pushq $0
 pushq $192
 jmp x86_common
.global x86_vector_193
x86_vector_193:
 pushq $0
 pushq $193
 jmp x86_common
.global x86_vector_194
x86_vector_194:
 pushq $0
 pushq $194
 jmp x86_common
.global x86_vector_195
x86_vector_195:
 pushq $0
 pushq $195
 jmp x86_common
.global x86_vector_196
x86_vector_196:
 pushq $0
 pushq $196
 jmp x86_common
.global x86_vector_197
x86_vector_197:
 pushq $0
 pushq $197
 jmp x86_common
.global x86_vector_198
x86_vector_198:
 pushq $0
 pushq $198
 jmp x86_common
.global x86_vector_199
x86_vector_199:
 pushq $0
 pushq $199
 jmp x86_common
.global x86_vector_200
x86_vector_200:
 pushq $0
 pushq $200
 jmp x86_common
.global x86_vector_201
x86_vector_201:
 pushq $0
 pushq $201
 jmp x86_common
.global x86_vector_202
x86_vector_202:
 pushq $0
 pushq $202
 jmp x86_common
.global x86_vector_203
x86_vector_203:
 pushq $0
 pushq $203
 jmp x86_common
.global x86_vector_204
x86_vector_204:
 pushq $0
 pushq $204
 jmp x86_common
.global x86_vector_205
x86_vector_205:
 pushq $0
 pushq $205
 jmp x86_common
.global x86_vector_206
x86_vector_206:
 pushq $0
 pushq $206
 jmp x86_common
.global x86_vector_207
x86_vector_207:
 pushq $0
 pushq $207
 jmp x86_common
.global x86_vector_208
x86_vector_208:
 pushq $0
 pushq $208
 jmp x86_common
.global x86_vector_209
x86_vector_209:
 pushq $0
 pushq $209
 jmp x86_common
.global x86_vector_210
x86_vector_210:
 pushq $0
 pushq $210
 jmp x86_common
.global x86_vector_211
x86_vector_211:
 pushq $0
 pushq $211
 jmp x86_common
.global x86_vector_212
x86_vector_212:
 pushq $0
 pushq $212
 jmp x86_common
.global x86_vector_213
x86_vector_213:
 pushq $0
 pushq $213
 jmp x86_common
.global x86_vector_214
x86_vector_214:
 pushq $0
 pushq $214
 jmp x86_common
.global x86_vector_215
x86_vector_215:
 pushq $0
 pushq $215
 jmp x86_common
.global x86_vector_216
x86_vector_216:
 pushq $0
 pushq $216
 jmp x86_common
.global x86_vector_217
x86_vector_217:
 pushq $0
 pushq $217
 jmp x86_common
.global x86_vector_218
x86_vector_218:
 pushq $0
 pushq $218
 jmp x86_common
.global x86_vector_219
x86_vector_219:
 pushq $0
 pushq $219
 jmp x86_common
.global x86_vector_220
x86_vector_220:
 pushq $0
 pushq $220
 jmp x86_common
.global x86_vector_221
x86_vector_221:
 pushq $0
 pushq $221
 jmp x86_common
.global x86_vector_222
x86_vector_222:
 pushq $0
 pushq $222
 jmp x86_common
.global x86_vector_223
x86_vector_223:
 pushq $0
 pushq $223
 jmp x86_common
.global x86_vector_224
x86_vector_224:
 pushq $0
 pushq $224
 jmp x86_common
.global x86_vector_225
x86_vector_225:
 pushq $0
 pushq $225
 jmp x86_common
.global x86_vector_226
x86_vector_226:
 pushq $0
 pushq $226
 jmp x86_common
.global x86_vector_227
x86_vector_227:
 pushq $0
 pushq $227
 jmp x86_common
.global x86_vector_228
x86_vector_228:
 pushq $0
 pushq $228
 jmp x86_common
.global x86_vector_229
x86_vector_229:
 pushq $0
 pushq $229
 jmp x86_common
.global x86_vector_230
x86_vector_230:
 pushq $0
 pushq $230
 jmp x86_common
.global x86_vector_231
x86_vector_231:
 pushq $0
 pushq $231
 jmp x86_common
.global x86_vector_232
x86_vector_232:
 pushq $0
 pushq $232
 jmp x86_common
.global x86_vector_233
x86_vector_233:
 pushq $0
 pushq $233
 jmp x86_common
.global x86_vector_234
x86_vector_234:
 pushq $0
 pushq $234
 jmp x86_common
.global x86_vector_235
x86_vector_235:
 pushq $0
 pushq $235
 jmp x86_common
.global x86_vector_236
x86_vector_236:
 pushq $0
 pushq $236
 jmp x86_common
.global x86_vector_237
x86_vector_237:
 pushq $0
 pushq $237
 jmp x86_common
.global x86_vector_238
x86_vector_238:
 pushq $0
 pushq $238
 jmp x86_common
.global x86_vector_239
x86_vector_239:
 pushq $0
 pushq $239
 jmp x86_common
.global x86_vector_240
x86_vector_240:
 pushq $0
 pushq $240
 jmp x86_common
.global x86_vector_241
x86_vector_241:
 pushq $0
 pushq $241
 jmp x86_common
.global x86_vector_242
x86_vector_242:
 pushq $0
 pushq $242
 jmp x86_common
.global x86_vector_243
x86_vector_243:
 pushq $0
 pushq $243
 jmp x86_common
.global x86_vector_244
x86_vector_244:
 pushq $0
 pushq $244
 jmp x86_common
.global x86_vector_245
x86_vector_245:
 pushq $0
 pushq $245
 jmp x86_common
.global x86_vector_246
x86_vector_246:
 pushq $0
 pushq $246
 jmp x86_common
.global x86_vector_247
x86_vector_247:
 pushq $0
 pushq $247
 jmp x86_common
.global x86_vector_248
x86_vector_248:
 pushq $0
 pushq $248
 jmp x86_common
.global x86_vector_249
x86_vector_249:
 pushq $0
 pushq $249
 jmp x86_common
.global x86_vector_250
x86_vector_250:
 pushq $0
 pushq $250
 jmp x86_common
.global x86_vector_251
x86_vector_251:
 pushq $0
 pushq $251
 jmp x86_common
.global x86_vector_252
x86_vector_252:
 pushq $0
 pushq $252
 jmp x86_common
.global x86_vector_253
x86_vector_253:
 pushq $0
 pushq $253
 jmp x86_common
.global x86_vector_254
x86_vector_254:
 pushq $0
 pushq $254
 jmp x86_common
.global x86_vector_255
x86_vector_255:
 pushq $0
 pushq $255
 jmp x86_common
x86_common:
 subq $304,%rsp
 movq %rax,0(%rsp)
 movq %rdi,8(%rsp)
 movq %rsi,16(%rsp)
 movq %rdx,24(%rsp)
 movq %rcx,32(%rsp)
 movq %r9,40(%rsp)
 movq %rbp,48(%rsp)
 movq %rbx,56(%rsp)
 movq %r8,64(%rsp)
 movq %r10,72(%rsp)
 movq %r11,80(%rsp)
 movq %r12,88(%rsp)
 movq %r13,96(%rsp)
 movq %r14,104(%rsp)
 movq %r15,112(%rsp)
 // Reserved logical registers must not expose an earlier stack owner's data.
 xorq %rax,%rax
 .set zero_slot,120
 .rept 14
 movq %rax,zero_slot(%rsp)
 .set zero_slot,zero_slot+8
 .endr
 movq %rax,248(%rsp)
 movq %rax,296(%rsp)
 cld
 movq 304(%rsp),%rax
 movq %rax,240(%rsp)
 movq 312(%rsp),%rax
 movq %rax,232(%rsp)
 movq 320(%rsp),%rax
 movq %rax,256(%rsp)
 movq 328(%rsp),%rax
 movq %rax,264(%rsp)
 movq 336(%rsp),%rax
 movq %rax,272(%rsp)
 movq 344(%rsp),%rax
 movq %rax,280(%rsp)
 movq 352(%rsp),%rax
 movq %rax,288(%rsp)
 movq %rsp,%rdi
 movq %rsp,%rbx
 andq $-16,%rsp
 call x86_dispatch
 testq %rax,%rax
 jz x86_leave_user
.if OGEN_INFERENCE
 movq %rax,%rbx
 movq %rax,%rdi
 call x86_inference_restore
 movq %rbx,%rax
.endif
 movq %rax,%rsp
 cmpq $0,280(%rsp)
 jne 1f
 leaq 296(%rsp),%rax
 movq $0,296(%rsp)
 movq %rax,280(%rsp)
1:
x86_restore:
 movq 0(%rsp),%rax
 movq 8(%rsp),%rdi
 movq 16(%rsp),%rsi
 movq 24(%rsp),%rdx
 movq 32(%rsp),%rcx
 movq 40(%rsp),%r9
 movq 48(%rsp),%rbp
 movq 56(%rsp),%rbx
 movq 64(%rsp),%r8
 movq 72(%rsp),%r10
 movq 80(%rsp),%r11
 movq 88(%rsp),%r12
 movq 96(%rsp),%r13
 movq 104(%rsp),%r14
 movq 112(%rsp),%r15
 addq $256,%rsp
 iretq
x86_leave_user:
.if OGEN_INFERENCE
 cmpq $0,INFERENCE_RETURN_SP(%rip)
 jne x86_leave_inference
.endif
 movq USER_RETURN_SP(%rip),%rsp
 popq %r15
 popq %r14
 popq %r13
 popq %r12
 popq %rbx
 popq %rbp
 ret
.if OGEN_INFERENCE
x86_leave_inference:
 movq INFERENCE_RETURN_SP(%rip),%rsp
 movq $0,INFERENCE_RETURN_SP(%rip)
 popq %r15
 popq %r14
 popq %r13
 popq %r12
 popq %rbx
 popq %rbp
 ret
.endif
.section .rodata
.global x86_vectors
x86_vectors:
 .quad x86_vector_0
 .quad x86_vector_1
 .quad x86_vector_2
 .quad x86_vector_3
 .quad x86_vector_4
 .quad x86_vector_5
 .quad x86_vector_6
 .quad x86_vector_7
 .quad x86_vector_8
 .quad x86_vector_9
 .quad x86_vector_10
 .quad x86_vector_11
 .quad x86_vector_12
 .quad x86_vector_13
 .quad x86_vector_14
 .quad x86_vector_15
 .quad x86_vector_16
 .quad x86_vector_17
 .quad x86_vector_18
 .quad x86_vector_19
 .quad x86_vector_20
 .quad x86_vector_21
 .quad x86_vector_22
 .quad x86_vector_23
 .quad x86_vector_24
 .quad x86_vector_25
 .quad x86_vector_26
 .quad x86_vector_27
 .quad x86_vector_28
 .quad x86_vector_29
 .quad x86_vector_30
 .quad x86_vector_31
 .quad x86_vector_32
 .quad x86_vector_33
 .quad x86_vector_34
 .quad x86_vector_35
 .quad x86_vector_36
 .quad x86_vector_37
 .quad x86_vector_38
 .quad x86_vector_39
 .quad x86_vector_40
 .quad x86_vector_41
 .quad x86_vector_42
 .quad x86_vector_43
 .quad x86_vector_44
 .quad x86_vector_45
 .quad x86_vector_46
 .quad x86_vector_47
 .quad x86_vector_48
 .quad x86_vector_49
 .quad x86_vector_50
 .quad x86_vector_51
 .quad x86_vector_52
 .quad x86_vector_53
 .quad x86_vector_54
 .quad x86_vector_55
 .quad x86_vector_56
 .quad x86_vector_57
 .quad x86_vector_58
 .quad x86_vector_59
 .quad x86_vector_60
 .quad x86_vector_61
 .quad x86_vector_62
 .quad x86_vector_63
 .quad x86_vector_64
 .quad x86_vector_65
 .quad x86_vector_66
 .quad x86_vector_67
 .quad x86_vector_68
 .quad x86_vector_69
 .quad x86_vector_70
 .quad x86_vector_71
 .quad x86_vector_72
 .quad x86_vector_73
 .quad x86_vector_74
 .quad x86_vector_75
 .quad x86_vector_76
 .quad x86_vector_77
 .quad x86_vector_78
 .quad x86_vector_79
 .quad x86_vector_80
 .quad x86_vector_81
 .quad x86_vector_82
 .quad x86_vector_83
 .quad x86_vector_84
 .quad x86_vector_85
 .quad x86_vector_86
 .quad x86_vector_87
 .quad x86_vector_88
 .quad x86_vector_89
 .quad x86_vector_90
 .quad x86_vector_91
 .quad x86_vector_92
 .quad x86_vector_93
 .quad x86_vector_94
 .quad x86_vector_95
 .quad x86_vector_96
 .quad x86_vector_97
 .quad x86_vector_98
 .quad x86_vector_99
 .quad x86_vector_100
 .quad x86_vector_101
 .quad x86_vector_102
 .quad x86_vector_103
 .quad x86_vector_104
 .quad x86_vector_105
 .quad x86_vector_106
 .quad x86_vector_107
 .quad x86_vector_108
 .quad x86_vector_109
 .quad x86_vector_110
 .quad x86_vector_111
 .quad x86_vector_112
 .quad x86_vector_113
 .quad x86_vector_114
 .quad x86_vector_115
 .quad x86_vector_116
 .quad x86_vector_117
 .quad x86_vector_118
 .quad x86_vector_119
 .quad x86_vector_120
 .quad x86_vector_121
 .quad x86_vector_122
 .quad x86_vector_123
 .quad x86_vector_124
 .quad x86_vector_125
 .quad x86_vector_126
 .quad x86_vector_127
 .quad x86_vector_128
 .quad x86_vector_129
 .quad x86_vector_130
 .quad x86_vector_131
 .quad x86_vector_132
 .quad x86_vector_133
 .quad x86_vector_134
 .quad x86_vector_135
 .quad x86_vector_136
 .quad x86_vector_137
 .quad x86_vector_138
 .quad x86_vector_139
 .quad x86_vector_140
 .quad x86_vector_141
 .quad x86_vector_142
 .quad x86_vector_143
 .quad x86_vector_144
 .quad x86_vector_145
 .quad x86_vector_146
 .quad x86_vector_147
 .quad x86_vector_148
 .quad x86_vector_149
 .quad x86_vector_150
 .quad x86_vector_151
 .quad x86_vector_152
 .quad x86_vector_153
 .quad x86_vector_154
 .quad x86_vector_155
 .quad x86_vector_156
 .quad x86_vector_157
 .quad x86_vector_158
 .quad x86_vector_159
 .quad x86_vector_160
 .quad x86_vector_161
 .quad x86_vector_162
 .quad x86_vector_163
 .quad x86_vector_164
 .quad x86_vector_165
 .quad x86_vector_166
 .quad x86_vector_167
 .quad x86_vector_168
 .quad x86_vector_169
 .quad x86_vector_170
 .quad x86_vector_171
 .quad x86_vector_172
 .quad x86_vector_173
 .quad x86_vector_174
 .quad x86_vector_175
 .quad x86_vector_176
 .quad x86_vector_177
 .quad x86_vector_178
 .quad x86_vector_179
 .quad x86_vector_180
 .quad x86_vector_181
 .quad x86_vector_182
 .quad x86_vector_183
 .quad x86_vector_184
 .quad x86_vector_185
 .quad x86_vector_186
 .quad x86_vector_187
 .quad x86_vector_188
 .quad x86_vector_189
 .quad x86_vector_190
 .quad x86_vector_191
 .quad x86_vector_192
 .quad x86_vector_193
 .quad x86_vector_194
 .quad x86_vector_195
 .quad x86_vector_196
 .quad x86_vector_197
 .quad x86_vector_198
 .quad x86_vector_199
 .quad x86_vector_200
 .quad x86_vector_201
 .quad x86_vector_202
 .quad x86_vector_203
 .quad x86_vector_204
 .quad x86_vector_205
 .quad x86_vector_206
 .quad x86_vector_207
 .quad x86_vector_208
 .quad x86_vector_209
 .quad x86_vector_210
 .quad x86_vector_211
 .quad x86_vector_212
 .quad x86_vector_213
 .quad x86_vector_214
 .quad x86_vector_215
 .quad x86_vector_216
 .quad x86_vector_217
 .quad x86_vector_218
 .quad x86_vector_219
 .quad x86_vector_220
 .quad x86_vector_221
 .quad x86_vector_222
 .quad x86_vector_223
 .quad x86_vector_224
 .quad x86_vector_225
 .quad x86_vector_226
 .quad x86_vector_227
 .quad x86_vector_228
 .quad x86_vector_229
 .quad x86_vector_230
 .quad x86_vector_231
 .quad x86_vector_232
 .quad x86_vector_233
 .quad x86_vector_234
 .quad x86_vector_235
 .quad x86_vector_236
 .quad x86_vector_237
 .quad x86_vector_238
 .quad x86_vector_239
 .quad x86_vector_240
 .quad x86_vector_241
 .quad x86_vector_242
 .quad x86_vector_243
 .quad x86_vector_244
 .quad x86_vector_245
 .quad x86_vector_246
 .quad x86_vector_247
 .quad x86_vector_248
 .quad x86_vector_249
 .quad x86_vector_250
 .quad x86_vector_251
 .quad x86_vector_252
 .quad x86_vector_253
 .quad x86_vector_254
 .quad x86_vector_255
