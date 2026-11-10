import { test, assert } from 'test:runner';

import { validateImportMap } from '../rt/deploy/importmap.js';

const encoder = new TextEncoder();
const the_error = (error) => error;

const files = (map, extra = []) => [
  { path: 'index.js', bytes: encoder.encode('') },
  { path: 'vendor/lib.js', bytes: encoder.encode('') },
  { path: 'vendor/pkg/a.js', bytes: encoder.encode('') },
  ...(map === null ? [] : [{ path: 'importmap.json', bytes: encoder.encode(JSON.stringify(map)) }]),
  ...extra,
];

const rejects = async (map, pattern) => {
  const error = await validateImportMap(files(map)).catch(the_error);
  assert.ok(error instanceof Error, 'expected a rejection');
  assert.match(error.message, pattern);
};

const maps = (text) => files(null, [{ path: 'importmap.json', bytes: encoder.encode(text) }]);

test('import map validation accepts valid maps and rejects bad ones', async () => {
  assert.equal(await validateImportMap(files(null)), undefined);
  assert.equal(
    await validateImportMap(files({ imports: { lib: './vendor/lib.js', 'pkg/': './vendor/pkg/' } })),
    undefined,
  );

  await rejects({ imports: { lib: './vendor/missing.js' } }, /missing file/);
  await rejects({ imports: { lib: 'node:crypto' } }, /bundle-relative/);
  await rejects({ imports: { lib: 'https://cdn.example/lib.js' } }, /bundle-relative/);
  await rejects({ scopes: {} }, /not supported/);
  await rejects({ imports: { './lib': './vendor/lib.js' } }, /bare specifier/);
  await rejects({ imports: { lib: '../outside.js' } }, /inside the bundle/);
  await rejects({ imports: { 'pkg/': './vendor/pkg' } }, /prefix/);

  const invalid = await validateImportMap(maps('not json')).catch(the_error);
  assert.ok(invalid instanceof Error);
  assert.match(invalid.message, /valid JSON/);
});
