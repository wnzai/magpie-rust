#!/usr/bin/env python3
"""Standalone raw-TCP check for slow-member tailing and cooldown probes."""
import json, os, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.request

THRESHOLD = 60.0
SUSTAIN = 2
COOLDOWN = 2

def read_request(c):
    data=b''
    while b'\r\n\r\n' not in data:
        x=c.recv(65536)
        if not x:return b'',b''
        data+=x
    h,rest=data.split(b'\r\n\r\n',1); n=0
    for line in h.split(b'\r\n')[1:]:
        k,_,v=line.partition(b':')
        if k.lower()==b'content-length': n=int(v)
    while len(rest)<n:
        x=c.recv(65536)
        if not x:break
        rest+=x
    return h,rest[:n]

def frame(payload):
    return f'{len(payload):x}\r\n'.encode()+payload+b'\r\n'

class Upstream:
    def __init__(self, slow_count):
        self.slow_count=slow_count; self.hits=0; self.lock=threading.Lock()
        self.sock=socket.socket(); self.sock.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
        self.sock.bind(('127.0.0.1',0)); self.sock.listen(32); self.port=self.sock.getsockname()[1]
        self.thread=threading.Thread(target=self.serve,daemon=True); self.thread.start()
    def serve(self):
        while True:
            try:c,_=self.sock.accept()
            except OSError:return
            threading.Thread(target=self.handle,args=(c,),daemon=True).start()
    def handle(self,c):
        try:
            h,_=read_request(c)
            if not h:return
            with self.lock: self.hits+=1; n=self.hits
            slow=n<=self.slow_count
            c.sendall(b'HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n')
            # Four content chunks over 1.2s gives ~33 tokens/s, below threshold.
            for i in range(4):
                ev=json.dumps({'id':'c','model':'m','choices':[{'index':0,'delta':{'content':f'part{i} '},'finish_reason':None}]})
                c.sendall(frame(f'data: {ev}\n\n'.encode())); c.flush if False else None
                if slow: time.sleep(.3)
            fin=json.dumps({'id':'c','model':'m','choices':[{'index':0,'delta':{},'finish_reason':'stop'}], 'usage': {'prompt_tokens':5,'completion_tokens':40,'total_tokens':45}})
            c.sendall(frame(f'data: {fin}\n\ndata: [DONE]\n\n'.encode())+b'0\r\n\r\n'); c.close()
        except OSError: pass
    def close(self):
        try:self.sock.close()
        except OSError:pass

def cli(binary,home,*args):
    env={'HOME':home,'USERPROFILE':home,'MAGPIE_RUST_HOME':home,'MAGPIE_RUST_NO_UPDATE_CHECK':'1','MOCK_API_KEY':'sk-slow','PATH':os.environ.get('PATH','')}
    subprocess.run([binary,'--home',home,*args],env=env,check=True,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)

def gateway(binary,home):
    env={'HOME':home,'USERPROFILE':home,'MAGPIE_RUST_HOME':home,'MAGPIE_RUST_NO_UPDATE_CHECK':'1','MOCK_API_KEY':'sk-slow','PATH':os.environ.get('PATH','')}
    p=subprocess.Popen([binary,'--home',home,'serve','--listen','127.0.0.1:0','--duplicate-window-ms','0','--slow-member-tps',str(THRESHOLD),'--slow-member-secs',str(SUSTAIN),'--slow-member-cooldown-secs',str(COOLDOWN)],env=env,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE,text=True)
    base=None; deadline=time.time()+15
    while time.time()<deadline:
        line=p.stderr.readline()
        if not line:break
        try:v=json.loads(line)
        except ValueError:continue
        if v.get('event')=='listening':base='http://'+v['address'];break
    if not base:
        rest=p.stderr.read(); p.terminate(); raise RuntimeError('gateway did not start '+rest)
    threading.Thread(target=lambda:list(p.stderr),daemon=True).start()
    return p,base

def get(base,path):
    with urllib.request.urlopen(base+path,timeout=15) as r:return json.loads(r.read())

def call(base):
    body=json.dumps({'model':'group/speed','stream':True,'messages':[{'role':'user','content':'go'}]}).encode()
    req=urllib.request.Request(base+'/v1/chat/completions',data=body,method='POST',headers={'content-type':'application/json'})
    with urllib.request.urlopen(req,timeout=20) as r:
        provider=r.headers.get('x-magpie-provider',''); r.read()
    return provider

def main():
    binary=os.path.abspath(sys.argv[1] if len(sys.argv)>1 else '../target/debug/magpie-rust')
    home=tempfile.mkdtemp(prefix='orca-magpie-slow-',dir=os.environ.get('TMPDIR','/tmp'))
    ups=[]; gw=None; ok=False
    try:
        slow=Upstream(2); fast=Upstream(0); ups=[slow,fast]
        cli(binary,home,'provider','add','slowp','--protocol','openai','--base-url',f'http://127.0.0.1:{slow.port}','--api-key-env','MOCK_API_KEY','--models','m')
        cli(binary,home,'provider','add','fastp','--protocol','openai','--base-url',f'http://127.0.0.1:{fast.port}','--api-key-env','MOCK_API_KEY','--models','m')
        cli(binary,home,'group','add','speed','models=slowp/m,fastp/m','routing=failover')
        gw,base=gateway(binary,home)
        # Two slow replies establish the sustained low-throughput state.
        assert call(base)=='slowp' and call(base)=='slowp'
        assert call(base)=='fastp', 'slow member was not moved to group tail'
        status=get(base,'/api/status'); members=status.get('slow_members',[])
        assert any(x.get('member')=='slowp/m' and x.get('reason')=='slow_output' for x in members), status
        before=slow.hits
        # Cooldown expiry triggers a probe. The third slowp request is fast
        # because the mock only slows its first two requests.
        time.sleep(COOLDOWN+0.4)
        assert call(base)=='fastp', 'cooldown request should use fast member while probing'
        time.sleep(1.0)
        assert call(base)=='slowp', 'healthy cooldown probe was not restored'
        assert slow.hits>=before+2, (before,slow.hits)
        status=get(base,'/api/status')
        assert not any(x.get('member')=='slowp/m' for x in status.get('slow_members',[])), status
        print('PASS moved-to-tail, cooldown-probe, restored-after-threshold, status slow_members')
        ok=True
    finally:
        if gw:
            gw.terminate()
            try:gw.wait(5)
            except subprocess.TimeoutExpired:gw.kill();gw.wait()
        for up in ups:up.close()
        shutil.rmtree(home,ignore_errors=True)
    return 0 if ok else 1

if __name__=='__main__':sys.exit(main())
