// Optional provenance tool. Run ./scripts/prepare-legacy.sh first.
import { createRequire } from 'node:module';
import { writeFileSync } from 'node:fs';
import { argon2Sync } from 'node:crypto';
const app = createRequire(
    new URL('../../target/legacy-tauri/package.json', import.meta.url),
);
if (app('./package.json').version !== '1.8.1')
    throw Error('Expected Kivarion 1.8.1');
globalThis.localStorage = { getItem: () => null, setItem() {} };
globalThis.document = {
    createElement() {
        return {};
    },
    documentElement: { setAttribute() {} },
};
const { createPinia, setActivePinia } = app('pinia');
setActivePinia(createPinia());
let bytes;
globalThis.window = {
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    __TAURI_INTERNALS__: {
        async invoke(command, args) {
            switch (command) {
                case 'pick_new_database_path':
                    return '/test/Kivarion.kdbx';
                case 'save_database':
                    bytes = args.slice();
                    return 1;
                case 'is_biometric_available':
                    return false;
                case 'remember_database':
                case 'remember_key_file':
                    return;
                default:
                    throw Error('unexpected IPC');
            }
        },
    },
};
app('kdbxweb').CryptoEngine.setArgon2Impl(
    async (
        password,
        salt,
        memory,
        passes,
        tagLength,
        parallelism,
        type,
        version,
    ) => {
        if (version !== 19 || ![0, 2].includes(type))
            throw Error('unsupported KDF');
        return new Uint8Array(
            argon2Sync(type === 0 ? 'argon2d' : 'argon2id', {
                message: Buffer.from(password),
                nonce: Buffer.from(salt),
                memory,
                passes,
                tagLength,
                parallelism,
            }),
        ).buffer;
    },
);
const { useDatabaseAuth } = app('./src/composables/useDatabaseAuth.js');
const form = useDatabaseAuth({ push() {} });
form.newDbName.value = 'Kivarion';
form.newPassword.value = form.newPasswordConfirm.value = '123';
await form.createDatabase();
if (!bytes || form.errorMessage.value) throw Error('Creation failed');
writeFileSync('fixtures/Kivarion-1.8.1.kdbx', bytes, {
    flag: 'wx',
    mode: 0o600,
});
