"""Translate only the two legacy VirGL TGSI aliases removed by Mesa 24.3.

SUB a,b,c = ADD a,b,-c; ABS a,b = MOV a,|b|. Keep the runtime sources
unchanged. Unknown operand syntax fails rather than being partially rewritten.
"""
import re

REGISTER = r'(?:IN|OUT|TEMP|IMM|CONST)\[\d+\](?:\.[xyzw]{1,4})?'


def normalize(source):
    text = source.decode('ascii')
    if not 0 < len(source) < 16384 or '\0' in text:
        raise ValueError('Unbounded or invalid shader source')
    lines = []
    for line in text.splitlines():
        words = line.strip().split(None, 1)
        if words and words[0] in ('SUB', 'ABS'):
            if len(words) != 2:
                raise ValueError('Missing legacy TGSI operands')
            args = [part.strip() for part in words[1].split(',')]
            count = 3 if words[0] == 'SUB' else 2
            if len(args) != count or not re.fullmatch(REGISTER, args[0]) or any(
                not re.fullmatch('-?' + REGISTER, arg) for arg in args[1:]
            ):
                raise ValueError('Unsupported legacy TGSI operands')
            if words[0] == 'SUB':
                negated = args[2][1:] if args[2].startswith('-') else '-' + args[2]
                line = f'ADD {args[0]}, {args[1]}, {negated}'
            else:
                line = f'MOV {args[0]}, |{args[1].removeprefix("-")}|'
        lines.append(line)
    normalized = ('\n'.join(lines) + '\n').encode('ascii')
    if len(normalized) >= 16384:
        raise ValueError('Normalized shader exceeds compiler limit')
    return normalized
