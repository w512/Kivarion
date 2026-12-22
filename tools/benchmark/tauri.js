import { nextTick } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import * as k from 'kdbxweb';
import { useStore } from './store.js';
import { loadDatabaseFromDisk, saveDatabase, readFileMtime } from './dbHelper.js';

const now = () => performance.timeOrigin + performance.now();
const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
async function waitFor(test) {
    for (let n = 0; n < 300; n++) {
        if (test()) return;
        await frame();
    }
    throw new Error('render deadline');
}
async function bench() {
    await router.isReady();
    await frame();
    const ready = now();
    const path = await invoke('bench_path');
    const store = useStore();
    const cycles = [];
    for (let i = 0; i < 3; i++) {
        const start = now();
        store.filePath = path;
        store.fileName = 'bench.kdbx';
        store.knownMtime = await readFileMtime(path);
        store.db = await loadDatabaseFromDisk(path, new k.Credentials(k.ProtectedValue.fromString('123')));
        const opened = now();
        await router.push('/database');
        await nextTick();
        store.selectedGroupUuid = 'all';
        const rows = () => document.querySelectorAll('[data-entry-uuid]');
        await waitFor(() => rows().length >= 2);
        const first = now();
        await invoke("bench_event",{event:"open"});
        rows()[0].click();
        await frame();
        const cardStart = now();
        rows()[1].click();
        await frame();
        await waitFor(()=>document.querySelector('.detail-title-row h2')?.title === rows()[1].querySelector('.entry-title').textContent);
        const card = now() - cardStart;
        const field = document.querySelector('input[placeholder="Search entries"]');
        const searchStart = now();
        field.value = 'Test 4999';
        field.dispatchEvent(new Event('input',{bubbles:true}));
        await waitFor(() => rows().length === 1 && rows()[0].textContent.includes('Test 4999'));
        const search = now() - searchStart;
        const entry = store.db.getDefaultGroup().groups.flatMap(g=>g.entries).find(e=>e.fields.get("Title")==="Test 4999");
        const saveStart = now();
        entry.pushHistory();
        entry.fields.set("Notes","cycle "+i);
        entry.times.lastModTime = new Date();
        await saveDatabase(store.db,store.fileName);
        cycles.push([opened-start, first-opened, card, search, now()-saveStart]);
        await invoke('bench_event',{event:'cycle'});
        store.db = null;
        await router.push('/');
        await frame();
    }
    await invoke('bench_event',{event:JSON.stringify({ready,cycles})});
}
bench().catch(err=>invoke('bench_event',{event:'failed '+String(err).slice(0,120)}))
    .finally(()=>invoke('quit_app'));
