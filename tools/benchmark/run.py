"""Measure new processes. RSS is for the host only (excludes WebKit helpers)."""
from pathlib import Path
import hashlib, json, os, platform, statistics, subprocess, time
root = Path(__file__).resolve().parents[2]
os.chdir(root)
fixture=Path('target/benchmark-input.kdbx')
def digest():
    return hashlib.sha256(fixture.read_bytes()).hexdigest()

def run(executable):
    start=time.time_ns()/1e6
    proc=subprocess.Popen([executable],stdout=subprocess.PIPE,text=True)
    rss=[]
    try:
        while proc.poll() is None:
            if time.time_ns()/1e6-start>30000: raise TimeoutError(executable)
            sample=subprocess.run(['ps','-o','rss=','-p',str(proc.pid)],capture_output=True,text=True)
            if sample.stdout.strip(): rss.append(int(sample.stdout)/1024)
            time.sleep(0.025)
    finally:
        if proc.poll() is None: proc.kill()
        output=proc.communicate()[0].splitlines()
    assert proc.returncode==0 and rss,output
    kdf=0
    opens=[]
    saves=[]
    data=None
    for line in output:
        if line.startswith('KDF '): kdf+=float(line[4:])
        if line=='BENCH open': opens.append(kdf); kdf=0
        if line=='BENCH cycle': saves.append(kdf); kdf=0
        if line.startswith('BENCH {'): data=json.loads(line[6:])
    assert data and len(data['cycles'])==len(opens)==len(saves)==3 and min(opens)>0,output
    return dict(start=data['ready']-start,peakHostMiB=max(rss),cycles=[
        dict(open=op,openKDF=opens[i],list=ui,first=op+ui,card=card,search=search,save=save,saveKDF=saves[i])
        for i,(op,ui,card,search,save) in enumerate(data['cycles'])])

results=dict(native=[],tauri=[])
report=dict(macOS=platform.mac_ver()[0],arch=platform.machine(),bytes=fixture.stat().st_size,
            sha256=digest(),entries=5000,window=[1140,730],unit='ms',runs=results)
for i in range(3):
    for name in (['native','tauri'] if i%2==0 else ['tauri','native']):
        exe='target/benchmark-native/Native' if name=='native' else 'target/benchmark-tauri/src-tauri/target/release/Kivarion'
        results[name].append(run(exe))
        assert digest()==report['sha256']
        print(name,i+1,flush=True)
for name,runs in results.items():
    samples=[cycle for run in runs for cycle in run['cycles']]
    print(name,{key:round(statistics.median(s[key] for s in rows),2)
                for rows in [runs,samples] for key in rows[0] if key!='cycles'})
path=Path('runs')/time.strftime('benchmark-%Y%m%d-%H%M%S.json')
path.parent.mkdir(exist_ok=True)
path.write_text(json.dumps(report,indent=2)+'\n')
print(path)
