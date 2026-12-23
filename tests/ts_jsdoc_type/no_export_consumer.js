// @flow

import type {
  PrivateAmbient, // ERROR: not exported
  PrivateAssert, // ERROR: not exported
  PrivateFirst, // ERROR: not exported
  PrivateGenericAfterTemplate, // ERROR: not exported
  PrivateImpl, // ERROR: not exported
  PrivateUser, // ERROR: not exported
  PublicAfterTemplate,
  PublicEnvelope,
  PublicFromPrivateGeneric,
  PublicSecond,
  PublicSeparateComment,
  PublicTrailing,
  SameCommentNum, // ERROR: not exported
  SameCommentOpA, // ERROR: not exported
} from './no_export';
import type {CjsPrivate} from './cjs_provider'; // ERROR: not exported
import type {DocPrivate, DocPublic} from './no_export_docblock'; // ERROR: DocPrivate not exported

// Exported types that reference `@flow-no-export` helpers still resolve cleanly across files.
declare const env: PublicEnvelope;
env.owner.age as number; // OK
env.owner.age as string; // ERROR

declare const fromGen: PublicFromPrivateGeneric;
fromGen.items as Array<string>; // OK
fromGen.items as Array<number>; // ERROR

[1] as PublicSecond; // OK
['x'] as PublicSecond; // ERROR

1 as PublicTrailing; // OK
'' as PublicSeparateComment; // OK
1 as PublicAfterTemplate; // OK
'' as DocPublic; // OK
