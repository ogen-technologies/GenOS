"""Bounded scalar oracle for the repository's trusted fragment TGSI sources.

Host only: no code generation, hardware access, loop/jump or application input.
This evaluates shader semantics in double precision, not Bifrost instructions.
References derived here still need numerical tolerance and physical validation.
"""
import math
import re

LIMITS={'IN':8,'CONST':1,'IMM':16,'TEMP':16,'OUT':1}
ARITY={'MOV':1,'ABS':1,'RCP':1,'RSQ':1,'SQRT':1,'ROUND':1,
       'ADD':2,'SUB':2,'MUL':2,'MIN':2,'MAX':2,'DP2':2,'SLT':2,'SGE':2,
       'MAD':3,'LRP':3}


def texture(width,height,fetch,*,linear):
    if not all(type(v)is int and 1<=v<=64 for v in (width,height)) or type(linear)is not bool:
        raise ValueError('Bounded public reference texture required')
    def sample(u,v):
        if not math.isfinite(u) or not math.isfinite(v):raise ValueError('Nonfinite texture coordinate')
        if not linear:
            return tuple(c/255. for c in fetch(min(width-1,max(0,math.floor(u*width))),
                                              min(height-1,max(0,math.floor(v*height)))))
        x=min(width-1.,max(0.,u*width-.5));y=min(height-1.,max(0.,v*height-.5))
        ix,iy=math.floor(x),math.floor(y);dx,dy=x-ix,y-iy
        pixels=[fetch(px,py) for py in (iy,min(iy+1,height-1)) for px in (ix,min(ix+1,width-1))]
        return tuple(((1.-dy)*((1.-dx)*pixels[0][c]+dx*pixels[1][c])
                      +dy*((1.-dx)*pixels[2][c]+dx*pixels[3][c]))/255. for c in range(4))
    return sample


def unorm(color):
    return bytes(round(min(1.,max(0.,c))*255.) for c in color)


def operand(token, *, destination=False):
    match=re.fullmatch(r'(-?)(IN|CONST|IMM|TEMP|OUT)\[(\d+)\](?:\.([xyzw]{1,4}))?',token)
    if not match:raise ValueError('Unsupported fragment operand')
    sign,bank,index,swizzle=match.groups();index=int(index)
    if index>=LIMITS[bank] or (destination and (sign or bank not in ('TEMP','OUT'))):
        raise ValueError('Fragment register outside its fixed bank')
    swizzle=swizzle or 'xyzw'
    if destination:
        if len(set(swizzle))!=len(swizzle):raise ValueError('Repeated write mask')
    elif len(swizzle)==1:swizzle*=4
    elif len(swizzle)!=4:raise ValueError('Source requires scalar or full swizzle')
    return bank,index,tuple('xyzw'.index(c) for c in swizzle),-1 if sign else 1


class Fragment:
    def __init__(self,source):
        if not isinstance(source,str) or len(source)>32768:raise ValueError('Bounded fragment source required')
        lines=[line.strip() for line in source.splitlines() if line.strip()]
        if not lines or lines[0]!='FRAG' or lines[-1]!='END':raise ValueError('Complete fragment required')
        self.immediates={};self.instructions=[];stack=[]
        for line in lines[1:-1]:
            if line.startswith('DCL '):
                if not re.fullmatch(r'DCL (?:IN\[[0-7]\], GENERIC\[[0-7]\], LINEAR|OUT\[0\], COLOR|'
                        r'SAMP\[[01]\]|SVIEW\[[01]\], 2D, FLOAT|CONST\[0\]|TEMP\[0\.\.(?:[0-9]|1[0-5])\])',line):
                    raise ValueError('Unsupported fragment declaration')
                continue
            if line.startswith('IMM['):
                match=re.fullmatch(r'IMM\[(\d+)\] FLT32 \{ ([^{}]+) \}',line)
                if not match:raise ValueError('Invalid immediate declaration')
                index=int(match[1]);values=tuple(float(v.strip()) for v in match[2].split(','))
                if index>=16 or index in self.immediates or len(values)!=4 or not all(map(math.isfinite,values)):
                    raise ValueError('Unbounded, duplicate or invalid immediate')
                self.immediates[index]=values
                continue
            op,*tail=line.split(maxsplit=1);tokens=tail[0].split(', ') if tail else []
            if op in ('IF','KILL_IF'):
                if len(tokens)!=1:raise ValueError('One condition required')
                args=(operand(tokens[0]),)
                if op=='IF':
                    stack.append(False)
                    if len(stack)>8:raise ValueError('Fragment branch depth exceeded')
            elif op in ('ELSE','ENDIF'):
                if tokens or not stack:raise ValueError('Unbalanced fragment branch')
                if op=='ELSE':
                    if stack[-1]:raise ValueError('Duplicate alternative branch')
                    stack[-1]=True
                else:stack.pop()
                args=()
            elif op=='TEX':
                if len(tokens)!=4 or tokens[2] not in ('SAMP[0]','SAMP[1]') or tokens[3]!='2D':
                    raise ValueError('Only two fixed 2D samplers allowed')
                args=(operand(tokens[0],destination=True),operand(tokens[1]),int(tokens[2][5]))
            else:
                plain=op.removesuffix('_SAT')
                if plain not in ARITY or len(tokens)!=ARITY[plain]+1:raise ValueError('Unsupported fragment instruction')
                args=(operand(tokens[0],destination=True),*(operand(t) for t in tokens[1:]))
            self.instructions.append((op,args))
            if len(self.instructions)>512:raise ValueError('Fragment instruction budget exceeded')
        if stack:raise ValueError('Unclosed fragment branch')

    def evaluate(self,inputs,constants,sample):
        samples=(sample,) if callable(sample) else tuple(sample)
        if not 1<=len(samples)<=2 or not all(callable(s) for s in samples):
            raise ValueError('One or two bounded reference samplers required')
        if len(inputs)!=8 or len(constants)!=1 or any(len(v)!=4 for v in (*inputs,*constants)):
            raise ValueError('Exact fragment input banks required')
        if not all(math.isfinite(v) for row in (*inputs,*constants) for v in row):
            raise ValueError('Finite inputs required')
        registers={('IN',i):list(v) for i,v in enumerate(inputs)}
        registers.update({('CONST',i):list(v) for i,v in enumerate(constants)})
        registers.update({('IMM',i):list(v) for i,v in self.immediates.items()})
        def value(arg,channel):
            bank,index,swizzle,sign=arg
            v=registers.get((bank,index),[None]*4)[swizzle[channel]]
            if v is None:raise ValueError('Read of undefined fragment component')
            return sign*v
        active=True;branches=[]
        for op,args in self.instructions:
            if op=='IF':
                condition=bool(value(args[0],0)) if active else False
                branches.append((active,condition));active=active and condition
                continue
            if op=='ELSE':
                parent,condition=branches[-1];active=parent and not condition
                continue
            if op=='ENDIF':
                active=branches.pop()[0];continue
            if not active:continue
            if op=='KILL_IF':
                if any(value(args[0],c)<0 for c in range(4)):return None
                continue
            dest,*sources=args;bank,index,channels,_=dest
            # Read all sources before committing, including self-swizzled writes.
            outputs={}
            if op=='TEX' and sources[1]>=len(samples):raise ValueError('Missing fragment sampler')
            texture=samples[sources[1]](value(sources[0],0),value(sources[0],1)) if op=='TEX' else None
            for c in channels:
                plain=op.removesuffix('_SAT')
                v=lambda n,k=c:value(sources[n],k)
                if texture is not None:result=texture[c]
                elif plain=='MOV':result=v(0)
                elif plain=='ABS':result=abs(v(0))
                elif plain=='RCP':result=1./v(0)
                elif plain=='RSQ':result=1./math.sqrt(v(0))
                elif plain=='SQRT':result=math.sqrt(v(0))
                elif plain=='ROUND':result=round(v(0))
                elif plain=='ADD':result=v(0)+v(1)
                elif plain=='SUB':result=v(0)-v(1)
                elif plain=='MUL':result=v(0)*v(1)
                elif plain=='MIN':result=min(v(0),v(1))
                elif plain=='MAX':result=max(v(0),v(1))
                elif plain=='DP2':result=sum(v(0,k)*v(1,k) for k in range(2))
                elif plain=='SLT':result=float(v(0)<v(1))
                elif plain=='SGE':result=float(v(0)>=v(1))
                elif plain=='MAD':result=v(0)*v(1)+v(2)
                elif plain=='LRP':result=v(0)*v(1)+(1.-v(0))*v(2)
                else:raise ValueError('Unreachable fragment operation')
                if not math.isfinite(result):raise ValueError('Nonfinite fragment arithmetic')
                outputs[c]=min(1.,max(0.,result)) if op.endswith('_SAT') else result
            row=registers.setdefault((bank,index),[None]*4)
            for c,v in outputs.items():row[c]=v
        output=registers.get(('OUT',0),[None]*4)
        if any(v is None for v in output):raise ValueError('Incomplete fragment color')
        return tuple(output)
