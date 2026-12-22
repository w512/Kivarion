import * as k from 'kdbxweb';
import { argon2Sync, createHash } from 'node:crypto';
export const hash = (data) =>
    createHash('sha256').update(new Uint8Array(data)).digest('hex');

k.CryptoEngine.setArgon2Impl(
    async (
        password,
        salt,
        memory,
        iterations,
        length,
        parallelism,
        type,
        version,
    ) => {
        if (version !== 19 || ![0, 2].includes(type))
            throw Error('Unsupported Argon2 parameters');
        const result = argon2Sync(type === 0 ? 'argon2d' : 'argon2id', {
            message: Buffer.from(password),
            nonce: Buffer.from(salt),
            memory,
            passes: iterations,
            parallelism,
            tagLength: length,
        });
        return new Uint8Array(result).buffer;
    },
);

const map = (m, f) =>
    Object.fromEntries(Array.from(m || [], ([key, value]) => [key, f(value)]));
export const id = (uuid) => uuid?.id ?? null;
const custom = (obj) => map(obj.customData, (v) => [v.value, v.lastModified]);
function entry(e) {
    return {
        uuid: id(e.uuid),
        icon: e.icon,
        customIcon: id(e.customIcon),
        previous: id(e.previousParentGroup),
        fields: map(e.fields, (v) =>
            v instanceof k.ProtectedValue ? [true, v.getText()] : [false, v],
        ),
        attachments: map(e.binaries, (b) => {
            const v = b.value ?? b;
            return hash(v.getBinary ? v.getBinary() : v);
        }),
        custom: custom(e),
        tags: e.tags,
        autoType: e.autoType,
        times: { ...e.times },
    };
}
export function snapshot(db, action) {
    const entries = {},
        groups = {};
    let changed = 0;
    function walk(g, parent = null) {
        groups[id(g.uuid)] = {
            parent,
            tags: g.tags,
            previous: id(g.previousParentGroup),
            times: { ...g.times },
            name: g.name,
            custom: custom(g),
            icon: g.icon,
            customIcon: id(g.customIcon),
        };
        for (const e of g.entries) {
            const current = entry(e),
                history = e.history.map(entry);
            if (
                ['edit', 'restore'].includes(action) &&
                e.fields.get('Title') === 'Prototype card'
            ) {
                history.push(structuredClone(current));
                if (action === 'restore')
                    Object.assign(current, structuredClone(history[0]));
                else current.fields.Title = [false, 'Edited card'];
                changed++;
            }
            entries[id(e.uuid)] = { parent: id(g.uuid), current, history };
        }
        for (const child of g.groups) walk(child, id(g.uuid));
    }
    db.groups.forEach((g) => walk(g));
    if (action === 'move') {
        const source = Object.values(groups).find((g) => g.name === 'Карты');
        source.previous = source.parent;
        source.parent = Object.keys(groups).find(
            (uuid) => groups[uuid].name === 'Target',
        );
    }
    if (['edit', 'restore'].includes(action) && changed !== 1)
        throw Error('Missing test entry');
    return {
        groups,
        entries,
        metadata: custom(db.meta),
        memoryProtection: db.meta.memoryProtection,
        deleted: db.deletedObjects
            .map((o) => [id(o.uuid), o.deletionTime])
            .sort(),
        binaries: db.binaries
            .getAllWithHashes()
            .map((b) => b.hash)
            .sort(),
        icons: map(db.meta.customIcons, (v) => [
            hash(v.data),
            v.name,
            v.lastModified,
        ]),
        recycle: id(db.meta.recycleBinUuid),
        enabled: db.meta.recycleBinEnabled,
        kdf: Object.fromEntries(
            db.header.kdfParameters
                .keys()
                .filter((key) => key !== 'S')
                .map((key) => {
                    const v = db.header.kdfParameters.get(key);
                    return [
                        key,
                        v instanceof ArrayBuffer ? hash(v) : Number(v),
                    ];
                }),
        ),
        cipher: id(db.header.dataCipherUuid),
    };
}
