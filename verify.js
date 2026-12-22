import * as k from 'kdbxweb';
import { hash, id, snapshot } from './tools/compat/snapshot.js';
import {
    existsSync,
    mkdirSync,
    mkdtempSync,
    readFileSync,
    writeFileSync,
} from 'node:fs';
import { compare } from './tools/compat/compare.js';
import { join } from 'node:path';

const cli =
    process.env.KEEPASSXC_CLI ||
    Bun.which('keepassxc-cli') ||
    '/Applications/KeePassXC.app/Contents/MacOS/keepassxc-cli';
if (!existsSync(cli))
    throw Error('Set KEEPASSXC_CLI to the keepassxc-cli executable');
const binary = join(
    process.env.CARGO_TARGET_DIR || 'target',
    'release',
    'kivarion-compat',
);
const fixture = 'fixtures/TestDatabase.kdbx';
const key = new Uint8Array(32).fill(42);
const secret = (s) => k.ProtectedValue.fromString(s);
const sums = readFileSync('fixtures/SHA256SUMS', 'utf8')
    .trim()
    .split('\n')
    .map((line) => line.split(/\s+/));
function inputsOk() {
    return (
        sums.length === 3 &&
        sums.every(([digest, path]) => hash(readFileSync(path)) === digest)
    );
}
if (!inputsOk()) throw Error('Fixture SHA-256 mismatch before run');
function version(...command) {
    const result = Bun.spawnSync(command);
    if (result.exitCode !== 0)
        throw Error('Version check failed: ' + command[0]);
    return (result.stdout.toString() || result.stderr.toString()).trim();
}
const report = {
    strict: true,
    versions: {
        rust: version('rustc', '--version'),
        cargo: version('cargo', '--version'),
        bun: Bun.version,
        keepass: Bun.TOML.parse(
            readFileSync('Cargo.lock', 'utf8'),
        ).package.find((p) => p.name === 'keepass').version,
        kdbxweb: require('kdbxweb/package.json').version,
        keepassxc: version(cli, '--version'),
    },
    fixtureSha256: Object.fromEntries(
        sums.map(([digest, path]) => [path, digest]),
    ),
    cases: [],
    rejected: [],
};
mkdirSync('runs', { recursive: true });
const dir = mkdtempSync('runs/check-');
const keyPath = dir + '/test.key';
writeFileSync(keyPath, key, { mode: 0o600 });
console.log(dir);
const credentials = (factor) =>
    new k.Credentials(
        factor === 'key'
            ? null
            : secret(factor === 'changed' ? 'test-rotated' : '123'),
        ['key', 'paired'].includes(factor) ? key.slice().buffer : undefined,
    );
const load = (path, factor) =>
    k.Kdbx.load(new Uint8Array(readFileSync(path)).buffer, credentials(factor));

const iconBytes = () =>
    Uint8Array.from(
        Buffer.from(
            'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=',
            'base64',
        ),
    ).buffer;

// Small reproductions, independent of the card, history and attachment tests.
async function iconFixture(path, kind) {
    const db = k.Kdbx.create(credentials('password'), 'Icons');
    db.header.versionMinor = 1;
    const entry = db.createEntry(db.getDefaultGroup());
    entry.icon = 66;
    entry.customIcon = k.KdbxUuid.random();
    db.meta.customIcons.set(entry.customIcon.id, {
        data: iconBytes(),
        name: kind === 'absent' ? undefined : 'test.png',
    });
    if (kind === 'empty') {
        // kdbxweb normally omits empty names. Force a present, empty XML node.
        const build = db.buildXml.bind(db);
        db.buildXml = (ctx) => {
            build(ctx);
            db.xml
                .getElementsByTagName('Icon')[0]
                .getElementsByTagName('Name')[0].textContent = '';
        };
    }
    writeFileSync(path, new Uint8Array(await db.save()), { mode: 0o600 });
}

async function generate(
    path,
    {
        factor,
        count = 1,
        minor = 1,
        chacha = false,
        argon = 'Argon2id',
        feature,
    },
) {
    const db = k.Kdbx.create(credentials(factor), 'Prototype');
    db.header.versionMinor = minor;
    db.setKdf(k.Consts.KdfId[argon]);
    if (chacha)
        db.header.dataCipherUuid = new k.KdbxUuid(k.Consts.CipherId.ChaCha20);
    const group = db.createGroup(db.getDefaultGroup(), 'Карты');
    db.createGroup(db.getDefaultGroup(), 'Target');
    const e = db.createEntry(group);
    e.fields.set('Title', 'Prototype card');
    e.fields.set('Password', secret('test-🔑'));
    e.fields.set('Extension.Test', secret('synthetic'));
    e.fields.set('TemplateRef', '{REF:U@T:Example}');
    e.autoType = {
        enabled: false,
        obfuscation: 0,
        defaultSequence: '{USERNAME}',
        items: [{ window: 'Example', keystrokeSequence: '{TAB}' }],
    };
    e.tags = ['A', 'B'];
    group.tags = ['Group'];
    db.meta.customData = new Map([
        [
            'Extension',
            {
                value: 'fixture-data',
                lastModified: new Date('2024-01-02T03:04:05Z'),
            },
        ],
    ]);
    group.customData = new Map([['GroupKey', { value: 'test-group' }]]);
    const removed = new k.KdbxDeletedObject();
    removed.uuid = k.KdbxUuid.random();
    removed.deletionTime = new Date('2024-01-02T03:04:05Z');
    db.deletedObjects.push(removed);
    e.fields.set('Card Number', secret('4111111111111111'));
    e.fields.set('PIN', secret('0123'));
    e.fields.set('CVV/CVC', secret('007'));
    e.autoType.enabled = false;
    e.customData = new Map([
        ['Kivarion.EntryTemplate', { value: 'credit-card:v1' }],
    ]);
    e.icon = 66;
    e.customIcon = k.KdbxUuid.random();
    db.meta.customIcons.set(e.customIcon.id, {
        data: iconBytes(),
        name: 'test.png',
    });
    group.icon = 48;
    group.customIcon = e.customIcon;
    e.icon = 0;
    e.times.lastModTime = new Date('2024-01-01T00:00:00Z');
    e.binaries.set(
        'old.bin',
        await db.createBinary(Uint8Array.of(0, 255, 1).buffer),
    );
    e.pushHistory();
    e.binaries.clear();
    e.icon = 66;
    e.times.lastModTime = new Date('2025-01-01T00:00:00Z');
    e.fields.set('Notes', 'middle');
    e.binaries.set(
        'middle.bin',
        await db.createBinary(Uint8Array.of(4, 5, 6).buffer),
    );
    e.pushHistory();
    e.binaries.clear();
    e.times.lastModTime = new Date('2025-02-01T00:00:00Z');
    // Unreferenced data must survive an ordinary save.
    await db.createBinary(Uint8Array.of(9, 8, 7).buffer);
    e.binaries.set(
        'файл.bin',
        await db.createBinary(Uint8Array.of(1, 0, 254).buffer),
    );
    e.fields.set('Notes', 'after history');
    if (minor) e.previousParentGroup = db.getDefaultGroup().uuid;
    for (let i = 1; i < count; i++) {
        const item = db.createEntry(group);
        item.fields.set('Title', 'Test ' + i);
        item.fields.set('Password', secret('synthetic-' + i));
    }
    if (feature) {
        const build = db.buildXml.bind(db);
        db.buildXml = (ctx) => {
            build(ctx);
            const first = (name) => db.xml.getElementsByTagName(name)[0];
            if (feature === 'unknown')
                first('Entry').appendChild(
                    db.xml.createElement('FutureExtension'),
                );
            if (feature === 'attribute')
                first('Meta').setAttribute('Future', 'yes');
        };
    }
    writeFileSync(path, new Uint8Array(await db.save()), { mode: 0o600 });
}

function xc(args, factor) {
    const res = Bun.spawnSync([cli, ...args], {
        stdin: Buffer.from(
            (factor === 'changed' ? 'test-rotated' : '123') + '\n',
        ),
        stdout: 'ignore',
    });
    if (res.exitCode !== 0) throw Error('KeePassXC failed');
}
function reject(input, name, factor, reason) {
    const output = join(dir, name + '.rejected.kdbx');
    const run = Bun.spawnSync([binary, input, output, 'copy', factor]);
    if (
        run.exitCode !== 1 ||
        existsSync(output) ||
        !run.stderr.toString().includes(reason)
    )
        throw Error('unexpected rejection result');
    report.rejected.push({ name, reason });
}
async function run(options) {
    const { name, action = 'copy', factor = 'password', file, deny } = options;
    const input = file || join(dir, name + '-input.kdbx');
    if (options.icon) await iconFixture(input, options.icon);
    else if (!file) await generate(input, options);
    if (name === 'xc-write')
        xc(['add', '-q', '-u', 'test', input, 'Added by KeePassXC'], factor);
    if (deny) {
        reject(input, name, factor, deny);
        return { name, readOnly: deny, unexpected: [] };
    }
    if (name === 'kivarion')
        reject(input, 'wrong-password', 'changed', 'INCORRECT_KEY');
    if (name === 'argon2id-key') {
        reject(input, 'missing-password', 'key', 'INCORRECT_KEY');
        reject(input, 'wrong-factor', 'password', 'INCORRECT_KEY');
        const corrupted = readFileSync(input);
        corrupted[corrupted.length - 50] ^= 1;
        const path = join(dir, 'damaged.kdbx');
        writeFileSync(path, corrupted, { mode: 0o600 });
        reject(path, 'damaged', factor, 'CORRUPT_BLOCK');
    }
    const before = await load(input, factor);
    if (
        name === 'xc-write' &&
        !before
            .getDefaultGroup()
            .entries.some((e) => e.fields.get('Title') === 'Added by KeePassXC')
    )
        throw Error('Independent write missing');
    const expected = snapshot(before, action);
    const cipher = id(before.header.dataCipherUuid);
    const kdf = Buffer.from(before.header.kdfParameters.get('$UUID')).toString(
        'base64',
    );
    if (!file && name !== 'xc-write' && !options.icon) {
        if (
            before.header.versionMinor !== (options.minor ?? 1) ||
            cipher !==
                (options.chacha
                    ? k.Consts.CipherId.ChaCha20
                    : k.Consts.CipherId.Aes) ||
            kdf !== k.Consts.KdfId[options.argon ?? 'Argon2id']
        )
            throw Error('Fixture profile mismatch');
        if (expected.binaries.length !== 4 || expected.deleted.length !== 1)
            throw Error('Fixture coverage mismatch');
    }
    if (options.icon) {
        const [icon] = Object.values(expected.icons);
        if (
            !icon ||
            icon[1] !==
                { named: 'test.png', absent: undefined, empty: '' }[
                    options.icon
                ] ||
            Object.values(expected.entries)[0].current.icon !== 66
        )
            throw Error('Icon fixture mismatch');
    }
    const inputHash = hash(readFileSync(input));
    const outputFactor = action === 'rekey' ? 'changed' : factor;
    let source = input;
    for (let i = 1; i <= 2; i++) {
        const output = join(dir, name + '-' + i + '.kdbx');
        const start = Date.now();
        const rust = Bun.spawnSync([
            binary,
            source,
            output,
            i === 1 ? action : 'copy',
            i === 1 ? factor : outputFactor,
        ]);
        if (rust.exitCode !== 0) {
            const code = rust.stderr.toString().match(/READ_ONLY_\w+/)?.[0];
            throw Error(code || 'Rust failed');
        }
        const end = Date.now();
        const keys = ['key', 'paired'].includes(outputFactor)
            ? ['-k', keyPath]
            : [];
        xc(
            [
                'ls',
                '-q',
                '-R',
                ...keys,
                ...(outputFactor === 'key' ? ['--no-password'] : []),
                output,
            ],
            outputFactor,
        );
        const result = await load(output, outputFactor);
        if (
            result.header.versionMajor !== 4 ||
            result.header.versionMinor !== 1
        )
            throw Error('unexpected output version');
        const actual = snapshot(result, 'copy');
        if (i === 1 && ['edit', 'restore'].includes(action)) {
            const id = Object.keys(expected.entries).find(
                (id) =>
                    expected.entries[id].current.fields.Title[1] ===
                    (action === 'edit' ? 'Edited card' : 'Prototype card'),
            );
            const updated = actual.entries[id].current.times.lastModTime;
            if (
                !(updated instanceof Date) ||
                updated.getTime() < start - 1000 ||
                updated.getTime() > end
            )
                throw Error('unexpected modification time');
            expected.entries[id].current.times.lastModTime = updated;
        }
        const unexpected = compare(expected, actual);
        if (unexpected.length) return { name, cycle: i, unexpected };
        source = output;
    }
    if (action === 'rekey')
        reject(source, 'old-credentials', factor, 'INCORRECT_KEY');
    if (inputHash !== hash(readFileSync(input))) throw Error('input changed');
    return {
        name,
        action,
        factor,
        inputVersion: '4.' + before.header.versionMinor,
        cipher: Object.keys(k.Consts.CipherId).find(
            (key) => k.Consts.CipherId[key] === cipher,
        ),
        kdf: ['Argon2d', 'Argon2id', 'Aes'].find(
            (key) => k.Consts.KdfId[key] === kdf,
        ),
        cycles: 2,
        unexpected: [],
    };
}
const scenarios = [
    { name: 'fixture', file: fixture },
    { name: 'kivarion', file: 'fixtures/Kivarion-1.8.1.kdbx' },
    {
        name: 'xc-legacy',
        file: 'fixtures/KeePassXC-2.7.12.kdbx',
        deny: 'READ_ONLY_VERSION',
    },
    { name: 'xc-write' },
    { name: 'argon2d', action: 'edit', minor: 0, argon: 'Argon2d' },
    { name: 'argon2id-key', action: 'edit', factor: 'paired', chacha: true },
    { name: 'key-only', factor: 'key', minor: 0, chacha: true },
    { name: 'move', action: 'move', argon: 'Argon2d', chacha: true },
    { name: 'restore', action: 'restore' },
    { name: 'rekey', action: 'rekey', factor: 'paired' },
    { name: 'fallback-id', icon: 'named' },
    { name: 'absent-name', icon: 'absent' },
    { name: 'empty-name', icon: 'empty' },
    { name: 'future-element', feature: 'unknown', deny: 'READ_ONLY_XML' },
    { name: 'future-attribute', feature: 'attribute', deny: 'READ_ONLY_XML' },
    { name: 'large', count: 5000, minor: 0, argon: 'Argon2d', action: 'edit' },
];
for (const options of scenarios) {
    try {
        const result = await run(options);
        report.cases.push(result);
        console.log(
            result.name,
            result.unexpected.length
                ? result.unexpected
                : result.readOnly || 'OK x2',
        );
    } catch (error) {
        console.error(options.name, 'verification failed');
        report.cases.push({ name: options.name, unexpected: ['execution'] });
    }
}
report.fixtureUnchanged = inputsOk();
report.exitCode =
    report.fixtureUnchanged && report.cases.every((c) => !c.unexpected.length)
        ? 0
        : 2;
writeFileSync(
    join(dir, 'report.json'),
    JSON.stringify(report, null, 2) + '\n',
    { mode: 0o600 },
);
console.log('report:', join(dir, 'report.json'));
process.exitCode = report.exitCode;
