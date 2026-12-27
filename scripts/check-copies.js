import * as k from 'kdbxweb';
import { snapshot } from '../tools/compat/snapshot.js';
import { compare } from '../tools/compat/compare.js';
import { existsSync, readFileSync } from 'node:fs';
import { strict as assert } from 'node:assert';
import { join } from 'node:path';
const cli =
    process.env.KEEPASSXC_CLI ||
    Bun.which('keepassxc-cli') ||
    '/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli';
if (!existsSync(cli))
    throw Error('Set KEEPASSXC_CLI to the keepassxc-cli executable');
const at = name => join(process.env.KIVARION_TEST_COPIES, name);
for (const [file, group, title, oldTitle] of [
    [at('edited.kdbx'), 'Native verification', 'Native verification entry', 'First title'],
    [at('new.kdbx'), 'Work', 'Native example', 'Native example'],
]) {
    const db = await k.Kdbx.load(
        new Uint8Array(readFileSync(file)).buffer,
        new k.Credentials(k.ProtectedValue.fromString('123')),
    );
    assert.equal(db.header.versionMajor, 4);
    assert.equal(db.header.versionMinor, 1);
    const entry = db.groups[0].groups.find(g => g.name === group)?.entries[0];
    assert.ok(entry && entry.fields.get('Title') === title);
    assert.ok(entry.fields.get('Password') instanceof k.ProtectedValue);
    assert.equal(entry.history.length, 1);
    assert.ok(entry.history[0].fields.get('Title') === oldTitle);
    if (file === at('edited.kdbx')) {
        const original = await k.Kdbx.load(
            new Uint8Array(readFileSync('fixtures/TestDatabase.kdbx')).buffer,
            new k.Credentials(k.ProtectedValue.fromString('123')),
        );
        const actual = snapshot(db);
        // Only the test group and its single new entry may differ from the input.
        const groupId = actual.entries[entry.uuid.id].parent;
        assert.ok(actual.groups[groupId].parent === db.groups[0].uuid.id);
        delete actual.groups[groupId];
        delete actual.entries[entry.uuid.id];
        assert.deepEqual(compare(snapshot(original), actual), []);
    }
    const result = Bun.spawnSync([cli, 'ls', '-q', '-R', file], { stdin: Buffer.from('123\n') });
    assert.ok(result.exitCode === 0 && result.stdout.toString().includes(title));
    console.log('kdbxweb and KeePassXC OK', file);
}

// Saved in place by the queue: key changed to 456, then a backup restored
// and one more group added. Backups beside it keep the old password.
{
    const file = at('autosaved.kdbx');
    const bytes = new Uint8Array(readFileSync(file)).buffer;
    const db = await k.Kdbx.load(bytes, new k.Credentials(k.ProtectedValue.fromString('456')));
    assert.equal(db.header.versionMajor, 4);
    assert.equal(db.header.versionMinor, 1);
    const names = db.groups[0].groups.map(g => g.name);
    assert.ok(names.includes('Autosaved after restore'));
    assert.ok(!names.includes('Before key change'));
    await assert.rejects(k.Kdbx.load(bytes, new k.Credentials(k.ProtectedValue.fromString('123'))));
    const backup = await k.Kdbx.load(
        new Uint8Array(readFileSync(file + '.bak')).buffer,
        new k.Credentials(k.ProtectedValue.fromString('456')),
    );
    assert.equal(backup.header.versionMinor, 1);
    const result = Bun.spawnSync([cli, 'ls', '-q', file], { stdin: Buffer.from('456\n') });
    assert.ok(result.exitCode === 0 && result.stdout.toString().includes('Autosaved after restore'));
    console.log('kdbxweb and KeePassXC OK', file);
}

// Written by an automatic lock that could not wait for a failed save.
{
    const file = at('recovery.kdbx');
    const bytes = new Uint8Array(readFileSync(file)).buffer;
    const db = await k.Kdbx.load(bytes, new k.Credentials(k.ProtectedValue.fromString('123')));
    assert.equal(db.header.versionMinor, 1);
    assert.ok(db.groups[0].groups.some(g => g.name === 'Blocked'));
    const result = Bun.spawnSync([cli, 'ls', '-q', file], { stdin: Buffer.from('123\n') });
    assert.ok(result.exitCode === 0 && result.stdout.toString().includes('Blocked'));
    console.log('kdbxweb and KeePassXC OK', file);
}

// A card with a protected custom field, attachments, a custom icon
// and history, written by the autosave queue after a restore.
{
    const file = at('features.kdbx');
    const db = await k.Kdbx.load(
        new Uint8Array(readFileSync(file)).buffer,
        new k.Credentials(k.ProtectedValue.fromString('123')),
    );
    assert.equal(db.header.versionMinor, 1);
    const entry = db.groups[0].entries.find(e => e.customData?.get('Kivarion.EntryTemplate'));
    assert.ok(entry, 'card entry');
    assert.equal(entry.customData.get('Kivarion.EntryTemplate').value, 'credit-card:v1');
    assert.equal(entry.fields.get('Title'), 'New credit card');
    const secret = name => {
        const value = entry.fields.get(name);
        assert.ok(value instanceof k.ProtectedValue, name + ' is protected');
        return value.getText();
    };
    assert.equal(secret('Card Number'), '0004 1111 1111 1111');
    assert.equal(secret('CVV/CVC'), '012');
    assert.equal(secret('PIN'), '0042');
    assert.equal(secret('Code word'), 'hidden');
    for (const name of ['Cardholder', 'Expiry Date'])
        assert.equal(typeof entry.fields.get(name), 'string', name + ' is plain');
    assert.equal(entry.fields.get('Expiry Date'), '08/29');
    assert.equal(entry.icon, 66);
    const icon = db.meta.customIcons.get(entry.customIcon?.id);
    assert.ok(icon?.data?.byteLength > 0, 'custom icon stored');
    const hash = async data => Buffer.from(await crypto.subtle.digest('SHA-256', data)).toString('hex');
    const binary = entry.binaries.get('scan.bin');
    const bytes = binary.value instanceof k.ProtectedValue ? binary.value.getBinary() : binary.value ?? binary;
    assert.equal(await hash(bytes), await hash(readFileSync(file + '.scan')));
    assert.deepEqual([...entry.binaries.keys()].sort(), ['notes.txt', 'scan.bin']);
    assert.ok(entry.history.length >= 7);
    assert.equal(entry.history.at(-1).fields.get('Title'), 'Changed card');
    assert.equal(entry.history.at(-1).fields.get('PIN').getText(), '9999');
    const show = Bun.spawnSync([cli, 'show', '-q', '-s', '-a', 'PIN', file, '/New credit card'], {
        stdin: Buffer.from('123\n'),
    });
    assert.ok(show.exitCode === 0 && show.stdout.toString().trim() === '0042', show.stderr.toString());
    const out = file + '.exported';
    const exported = Bun.spawnSync([cli, 'attachment-export', '-q', file, '/New credit card', 'scan.bin', out], {
        stdin: Buffer.from('123\n'),
    });
    assert.equal(exported.exitCode, 0, exported.stderr.toString());
    assert.equal(await hash(readFileSync(out)), await hash(readFileSync(file + '.scan')));
    console.log('kdbxweb and KeePassXC OK', file);
}
