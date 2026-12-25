#!/usr/bin/env python3
"""Disposable local Mongo replica set + Redis. Never touches existing containers.
Secrets remain in a mode-0600 JSON file; stdout contains endpoints and paths only.
"""
import argparse,json,os,pathlib,secrets,socket,subprocess,tempfile,time

def run(args,input=None):
    result=subprocess.run(args,input=input,text=True,capture_output=True,timeout=90)
    if result.returncode: raise RuntimeError('fixture command failed: '+args[0]+' '+args[1])
    return result.stdout.strip()
def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1',0));return sock.getsockname()[1]
def write(path,text,mode=0o600):
    fd=os.open(path,os.O_WRONLY|os.O_CREAT|os.O_EXCL,mode)
    with os.fdopen(fd,'w') as file:file.write(text)
def cleanup(config):
    for name in config['containers']:
        label=run(['docker','inspect','--format','{{index .Config.Labels "ogen.ecosystem.test"}}',name])
        if label!=config['nonce']:raise RuntimeError('fixture ownership mismatch')
        run(['docker','rm','--force',name])
def main():
    parser=argparse.ArgumentParser();parser.add_argument('action',choices=['start','stop']);parser.add_argument('--state');args=parser.parse_args()
    if args.action=='stop':
        config=json.loads(pathlib.Path(args.state).read_text());cleanup(config);print('Disposable ecosystem containers removed.');return
    nonce=secrets.token_hex(6);directory=pathlib.Path(tempfile.mkdtemp(prefix='ogen-ecosystem-test-'));os.chmod(directory,0o700)
    mongoport,redisport=port(),port();password,redispassword=secrets.token_hex(24),secrets.token_hex(24)
    key=directory/'mongo.key';write(key,secrets.token_hex(64)+'\n',0o400)
    redisconf=directory/'redis.conf';write(redisconf,f'bind 0.0.0.0\nport {redisport}\nprotected-mode yes\nrequirepass {redispassword}\nsave ""\nappendonly no\n')
    mongo=f'ogen-ecosystem-test-{nonce}-mongo';redis=f'ogen-ecosystem-test-{nonce}-redis';created=[]
    config={'schema':'ogen.ecosystem.infra.v1','nonce':nonce,'directory':str(directory),'containers':created,'mongoPort':mongoport,'redisPort':redisport,'mongoUri':f'mongodb://fixture:{password}@127.0.0.1:{mongoport}/admin?authSource=admin','redisPassword':redispassword,'env':{}}
    try:
        for name,image,mount,command in [
            (mongo,'mongo:7.0',f'{key}:/run/ogen-mongo.key:ro',['mongod','--bind_ip_all','--port',str(mongoport),'--replSet','ogenfixture','--auth','--keyFile','/run/ogen-mongo.key']),
            (redis,'redis:7.4.10-alpine',f'{redisconf}:/run/ogen-redis.conf:ro',['redis-server','/run/ogen-redis.conf'])]:
            p=mongoport if name==mongo else redisport
            run(['docker','run','--detach','--name',name,'--label',f'ogen.ecosystem.test={nonce}','--user',f'{os.getuid()}:{os.getgid()}','--security-opt','no-new-privileges','--cap-drop','ALL','--publish',f'127.0.0.1:{p}:{p}','--tmpfs',f'/data/db:rw,nosuid,noexec,size=512m,uid={os.getuid()},gid={os.getgid()}','--tmpfs',f'/data/configdb:rw,nosuid,noexec,size=32m,uid={os.getuid()},gid={os.getgid()}','--volume',mount,'--entrypoint',command[0],image,*command[1:]])
            created.append(name)
        def mongojs(js):return run(['docker','exec','-i',mongo,'mongosh','--quiet','--port',str(mongoport),'--file','/dev/stdin'],js)
        for attempt in range(40):
            try:mongojs('db.adminCommand({ping:1});');break
            except RuntimeError:
                if attempt==39:raise
                time.sleep(.5)
        mongojs('rs.initiate({_id:"ogenfixture",members:[{_id:0,host:"127.0.0.1:'+str(mongoport)+'"}]});')
        for attempt in range(40):
            try:
                if 'PRIMARY_READY' in mongojs('if(!db.hello().isWritablePrimary)throw Error("waiting");print("PRIMARY_READY");'):break
            except RuntimeError:
                if attempt==39:raise
                time.sleep(.5)
        mongojs('db.getSiblingDB("admin").createUser({user:"fixture",pwd:'+json.dumps(password)+',roles:[{role:"root",db:"admin"}]});')
        env=config['env']
        for prefix,database in [('MONGO_CORE','ogen_ecosystem_control'),('MONGO_STORE','ogen_ecosystem_store'),('MONGO_CLOUD','ogen_ecosystem_cloud')]:
            env.update({prefix+'_HOST':'127.0.0.1',prefix+'_PORT':str(mongoport),prefix+'_NAME':database,prefix+'_USERNAME':'fixture',prefix+'_PASSWORD':password})
        env.update({'REDIS_SECURITY_HOST':'127.0.0.1','REDIS_SECURITY_PORT':str(redisport),'REDIS_SECURITY_PASSWORD':redispassword,'REDIS_SECURITY_DB':'0'})
        state=directory/'env.json';write(state,json.dumps(config,indent=2)+'\n');print(json.dumps({'state':str(state),'mongo':'127.0.0.1:'+str(mongoport),'redis':'127.0.0.1:'+str(redisport),'containers':created}))
    except Exception:
        for name in created:
            result=subprocess.run(["docker","logs",name],text=True,capture_output=True,timeout=10)
            write(directory/(name+".log"),(result.stdout+result.stderr).replace(key.read_text().strip(),"[redacted fixture key]"))
        print(json.dumps({"failedFixtureLogs":str(directory)}))
        if created:cleanup(config)
        raise
if __name__=='__main__':main()
