// @flow

global as typeof globalThis; // OK: no libdef-override
module.id as string; // OK: no libdef-override
require.resolve('./exports_hint') as string; // OK: no libdef-override
