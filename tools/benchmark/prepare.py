"""Instrument a disposable source copy. No changes to the installed application."""
from pathlib import Path
import json, shutil, subprocess
root=Path(__file__).resolve().parents[2]
src=root/'target/legacy-tauri'
work=root/'target/benchmark-tauri'
work.mkdir(exist_ok=True)
for name in ['src','public','src-tauri/src','src-tauri/icons','src-tauri/capabilities']:
    shutil.copytree(src/name,work/name,dirs_exist_ok=True)
for name in ['index.html','vite.config.js','package.json','src-tauri/Cargo.toml','src-tauri/Cargo.lock','src-tauri/build.rs']:
    shutil.copy2(src/name,work/name)
if not (work/'node_modules').exists(): (work/'node_modules').symlink_to(src/'node_modules')
with (work/"src-tauri/Cargo.toml").open("a") as f: print("\n[workspace]",file=f)
cfg=json.loads((src/'src-tauri/tauri.conf.json').read_text())
cfg['identifier']='app.kivarion.benchmark.tauri'
cfg['app']['windows'][0].update(width=1140,height=730)
(work/'src-tauri/tauri.conf.json').write_text(json.dumps(cfg))
p=work/'src/main.js'
p.write_text(p.read_text()+'\n'+Path(__file__).with_name('tauri.js').read_text())
p=work/'src-tauri/src/lib.rs'
s=p.read_text().replace('app.manage(access);','''let dir = tempfile::tempdir()?;
            let fixture = dir.path().join("bench.kdbx");
            std::fs::copy(env!("BENCH_FIXTURE"), &fixture)?;
            access.grant_database(&fixture);
            app.manage(dir);
            app.manage(access);''').replace('            crypto::argon2_hash,','            bench_path, bench_event, crypto::argon2_hash,')
p.write_text(s+'''
#[tauri::command]
fn bench_path(dir: tauri::State<tempfile::TempDir>) -> String {
    dir.path().join("bench.kdbx").to_string_lossy().into_owned()
}
#[tauri::command]
fn bench_event(event:String) { println!("BENCH {event}"); }
''')
p=work/'src-tauri/src/crypto.rs'
p.write_text(p.read_text().replace('        Argon2::new(self.algorithm','        let t=std::time::Instant::now();\n        Argon2::new(self.algorithm').replace('        Ok(out)','        println!("KDF {}",t.elapsed().as_secs_f64()*1000.);\n        Ok(out)',1))
import os
subprocess.run(['bun','run','tauri','build','--no-bundle'],cwd=work,env={**os.environ,'BENCH_FIXTURE':str(root/'target/benchmark-input.kdbx')},check=True)
