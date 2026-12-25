#!/usr/bin/env python3
"""Only a public production-schema routing fixture; never records user inputs."""
import argparse,json,resource,struct,subprocess,time
from pathlib import Path
from lab import ROOT,CACHE,assets,checked,fingerprint
PROMPT=b'<|im_start|>system\nYou are the local OGEN UI router. Goal: open settings. Return JSON only, no extra fields. Exact shape: {"schema":1,"kind":"tools","calls":[{"tool":"os.navigate","intention":"Open settings","args":{"screen":"settings"}}]}<|im_end|>\n<|im_start|>user\nOpen settings.<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n'
def main():
 parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('--model',choices=('qwen35-2b-q4km','qwen35-08b-q4km','qwen25-coder-15b-q4km'),default='qwen35-08b-q4km');parser.add_argument('--profile',choices=('sse2','avx2'),default='sse2');parser.add_argument('--fixture',choices=('mini','router','studio'),default='mini');parser.add_argument('--context',type=int,choices=(768,1024),default=1024);parser.add_argument('--output',type=int,choices=(64,128),default=128);parser.add_argument('--disable-thinking',action='store_true');parser.add_argument('--typed-schema',action='store_true');args=parser.parse_args()
 entry=assets()[args.model];model=checked(CACHE/'models'/entry['file'],entry)
 binary=CACHE/('ogen-llama-capsule'+('-avx2'if args.profile=='avx2'else''));metadata=json.loads(binary.with_suffix('.json').read_text())
 assert metadata['image_sha256']==fingerprint(binary)[1]and metadata['worker_sha256']==fingerprint(ROOT/'native/inference/worker.cpp')[1]
 if args.profile=='avx2':
  flags=Path('/proc/cpuinfo').read_text().split('flags',1)[1].split('\n',1)[0].split();assert all(x in flags for x in ('avx2','fma','f16c','bmi2')),'AVX2 host profile unavailable'
 before=resource.getrusage(resource.RUSAGE_CHILDREN);start=time.monotonic()
 prompt=PROMPT if args.fixture=='mini' else (ROOT/'artifacts'/('assistant-'+args.fixture+'-production-prompt.txt')).read_bytes()
 if args.model=='qwen25-coder-15b-q4km':
  suffix=b'<think>\n\n</think>\n\n'
  assert prompt.endswith(suffix),'Expected exact Qwen3.5-only empty template suffix'
  prompt=prompt[:-len(suffix)]
 if args.disable_thinking:prompt+=b'<think>\n\n</think>\n\n'
 assert 0<len(prompt)<=16384
 schema=b''
 if args.typed_schema:
  assert args.fixture in ('router','studio')
  schema=(ROOT/'artifacts'/('assistant-'+args.fixture+'-schema.json')).read_bytes()
  assert 0<len(schema)<=32768
 wire=b'OGIQ0001'+struct.pack('<II',len(prompt),len(schema))+prompt+schema if schema else prompt
 process=subprocess.run([str(binary),str(model),str(args.context),str(args.output)],input=wire,capture_output=True,timeout=180,env={'LANG':'C','LC_ALL':'C'})
 after=resource.getrusage(resource.RUSAGE_CHILDREN)
 assert 48<=len(process.stdout)<=16432
 frame=struct.unpack('<6I3Q',process.stdout[:48]);text=process.stdout[48:]
 assert frame[0]==0x4649474f and frame[1]==1 and frame[3]<=args.output and frame[4]==len(text)and frame[5]==0
 validator=[str(ROOT/'target/debug/examples/validate_tool')]
 if args.fixture!='mini':validator.append(args.fixture)
 valid=subprocess.run(validator,input=text,capture_output=True,timeout=15)
 report={'schema':1,'scope':'linux-host-public-production-prompt' if args.fixture!='mini' else 'linux-host-public-json-fixture','fixture':args.fixture,'prompt_bytes':len(prompt),'prompt_sha256':__import__('hashlib').sha256(prompt).hexdigest(),'model':entry['version'],'model_sha256':entry['sha256'],'image_sha256':metadata['image_sha256'],'engine_commit':metadata['engine']['commit'],'isa':metadata['isa'],'context_tokens':args.context,'max_output_tokens':args.output,'tokens':frame[3],'worker_status':frame[2],'exit_code':process.returncode,'load_us':frame[6],'prefill_us':frame[7],'decode_us':frame[8],'wall_seconds':round(time.monotonic()-start,3),'cpu_seconds':round(after.ru_utime+after.ru_stime-before.ru_utime-before.ru_stime,3),'max_rss_kib':after.ru_maxrss,'public_fixture_json':text.decode(),'production_schema_validated':valid.returncode==0,'validator_result':valid.stdout.decode().strip(),'native_ogen_admitted':False,'microphone_used':False}
 report['empty_thinking_template_suffix']=args.disable_thinking
 report['typed_schema_bytes']=len(schema);report['typed_schema_sha256']=__import__('hashlib').sha256(schema).hexdigest()if schema else None
 report['prefill_batch']=metadata.get('prefill_batch',32)
 output=ROOT/'artifacts'/('inference-host-'+args.model+'-'+args.profile+'-'+args.fixture+'-'+str(args.context)+'-'+str(args.output)+('-typed'if args.typed_schema else'')+('-no-thinking' if args.disable_thinking else '')+'.json');output.write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report,indent=2))
 assert process.returncode==0 and frame[2]==0 and valid.returncode==0,valid.stderr
if __name__=='__main__':main()
