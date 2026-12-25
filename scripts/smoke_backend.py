#!/usr/bin/env python3
"""Isolated, disposable Mongo/Redis/Gen-Node runtime; no ports published.
Reuses local images, never pulls them and removes only containers it creates."""
import json,os,secrets,subprocess,tempfile,time,uuid
from pathlib import Path
ROOT=Path(__file__).resolve().parent.parent
def run():
    name='ogen-store-test-'+uuid.uuid4().hex[:10];containers=[]
    # Mongo 8 refuses Linux 6.19..7.0.13 (SERVER-121912); use the
    # supported 7.x allocator for this disposable local integration fixture.
    mongo_image=os.environ.get('GEN_TEST_MONGO_IMAGE','mongo:7.0.32')
    (ROOT/'server/store/.private').mkdir(exist_ok=True,mode=0o700)
    def docker(*args,check=True):
        result=subprocess.run(['docker',*map(str,args)],check=False,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        if check and result.returncode:raise RuntimeError(result.stderr)
        return result
    with tempfile.TemporaryDirectory(prefix='ogen-backend-test-') as directory:
        folder=Path(directory);password=secrets.token_hex(32)
        def secret(name,value):
            path=folder/name;path.write_bytes(value if isinstance(value,bytes) else value.encode());path.chmod(0o600);return path
        secret('node-state.key',secrets.token_hex(32));secret('mongo-password',password);secret('store.key',os.urandom(64));secret('setup.token',secrets.token_hex(32));secret('mfa.token',secrets.token_hex(32))
        secret('mongo.env',f'MONGO_INITDB_ROOT_USERNAME=test\nMONGO_INITDB_ROOT_PASSWORD={password}\n')
        secret('redis.conf',f'bind 0.0.0.0\nprotected-mode yes\nrequirepass {password}\nsave ""\nappendonly no\n')
        # The redis process is unprivileged; the disposable config is read-only.
        (folder/'redis.conf').chmod(0o644)
        env={'NODE_ENV':'production','OGEN_CONTRACT_VALIDATOR':'/opt/gen-app-tool','GEN_NODE_STATE_KEY_FILE':'/app/.private/node-state.key','PORT':'8080','STORE_PUBLIC_URL':'https://store.ogen.test','GEN_NODE_INSTANCE_KEY':name,'STORE_KEY_FILE':'/app/.private/store.key','STORE_OBJECTS_DIR':'/app/.private/objects','GEN_ADMIN_SETUP_TOKEN_FILE':'/app/.private/setup.token','GEN_ADMIN_MFA_ENROLLMENT_TOKEN_FILE':'/app/.private/mfa.token','REDIS_SECURITY_HOST':'redis','REDIS_SECURITY_PORT':'6379','REDIS_SECURITY_PASSWORD':password}
        for prefix,database in [('MONGO_CORE','ogen_control'),('MONGO_STORE','ogen_store')]:
            env.update({f'{prefix}_HOST':'mongo',f'{prefix}_PORT':'27017',f'{prefix}_NAME':database,f'{prefix}_USERNAME':'test',f'{prefix}_PASSWORD':password})
        secret('backend.env','\n'.join(f'{key}={value}' for key,value in env.items())+'\n')
        docker('network','create','--internal','--label','ogen.test=store',name)
        try:
            containers.append(docker('run','-d','--pull','never','--name',name+'-mongo','--network',name,'--network-alias','mongo','--memory','1024m','--tmpfs','/data/db:size=536870912','--tmpfs','/data/configdb:size=16777216','--env-file',folder/'mongo.env',mongo_image,'--wiredTigerCacheSizeGB','0.25').stdout.strip())
            containers.append(docker('run','-d','--pull','never','--name',name+'-redis','--network',name,'--network-alias','redis','--memory','96m','--mount',f'type=bind,source={folder}/redis.conf,target=/etc/redis.conf,readonly','redis:7.4.10-alpine','redis-server','/etc/redis.conf').stdout.strip())
            time.sleep(3)
            containers.append(docker('run','-d','--pull','never','--name',name+'-api','--network',name,'--memory','512m','--user',f'{os.getuid()}:{os.getgid()}','--read-only','--tmpfs','/tmp:size=16777216','--mount',f'type=bind,source={ROOT}/server/store,target=/app,readonly','--mount',f'type=bind,source={folder},target=/app/.private','--mount',f'type=bind,source={ROOT}/target/debug/gen-app-tool,target=/opt/gen-app-tool,readonly','--mount',f'type=bind,source={ROOT}/.tools/node/bin/node,target=/opt/node,readonly','--mount','type=bind,source=/lib/x86_64-linux-gnu/libatomic.so.1,target=/lib/x86_64-linux-gnu/libatomic.so.1,readonly','--env-file',folder/'backend.env','--workdir','/app','--entrypoint','/opt/node','mongo:8.0.34','scripts/start.cjs').stdout.strip())
            script="const r=await fetch('http://127.0.0.1:8080/_gen-node/live');if(r.status!==200){console.log(r.status,await r.text());process.exit(2);}console.log('live');"
            end=time.monotonic()+50
            while True:
                result=docker('exec',containers[-1],'/opt/node','--input-type=module','-e',script,check=False)
                if result.returncode==0:break
                if time.monotonic()>end or docker('inspect','--format','{{.State.Status}}',containers[-1]).stdout.strip()=='exited':
                    logs=[result.stdout,result.stderr]
                    for container in containers:
                        log=docker('logs','--tail','35',container,check=False);logs.append(log.stdout+log.stderr)
                    raise RuntimeError(('\n'.join(logs)).replace(password,'[redacted]')[-15000:])
                time.sleep(.5)
            checks="""
const base='http://127.0.0.1:8080';
// First production boot must stay quarantined until the operator approves the
// measured code through native Admin. The fixture must not auto-approve itself.
const ready=await fetch(base+'/_gen-node/ready');if(ready.status!==503)throw new Error('unapproved_readiness_'+ready.status);
const catalogue=await fetch(base+'/catalog/v1');const data=await catalogue.text();
if(catalogue.status!==503||!data.includes('code_integrity'))throw new Error('unapproved_catalogue_'+catalogue.status+' '+data);
for(const endpoint of ['/catalog/publish','/publishers/approve','/publishers/revoke']){
 const denied=await fetch(base+endpoint,{method:'POST',headers:{'Content-Type':'application/json','Origin':'https://store.ogen.test','X-Forwarded-Proto':'https'},body:'{}'});
 if(![400,401,403,503].includes(denied.status))throw new Error('anonymous_write_'+denied.status);
}
const admin=await fetch(base+'/_gen-admin');if(![200,302,401,403].includes(admin.status))throw new Error('admin_recovery_unavailable_'+admin.status);
console.log('PASS: real Gen-Node startup, Mongo/Redis, production code quarantine, anonymous write rejection, Admin recovery available');
"""
            result=docker('exec',containers[-1],'/opt/node','--input-type=module','-e',checks);print(result.stdout,end='')
        finally:
            for suffix in ['api','redis','mongo']:docker('rm','-fv',name+'-'+suffix,check=False)
            docker('network','rm',name,check=False)
if __name__=='__main__':run()
