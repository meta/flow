import {
  Exported,
  Implicit,
  implicitFunction,
  implicitValue,
  ImplicitNamespace,
} from 'export-modifier';
import type {ImplicitInterface, ImplicitAlias} from 'export-modifier';
import {aliased, Inner, Implicit as Implicit2} from 'export-import';
import type {ImplicitInterface as ImplicitInterface2} from 'export-import';
import {Listed} from 'export-list';
import {Listed as Listed2} from 'export-star';
import value from 'export-default';

new Exported();
new Implicit();
implicitFunction() as string;
implicitValue as number;
ImplicitNamespace.value as string;
({x: 1}) as ImplicitInterface;
's' as ImplicitAlias;
aliased as string;
Inner.value as string;
new Implicit2();
({x: 1}) as ImplicitInterface2;
new Listed();
new Listed2();
value as number;

implicitValue as string; // ERROR
({x: 's'}) as ImplicitInterface; // ERROR

import {Hidden} from 'export-list'; // ERROR
import {Hidden as Hidden2} from 'export-star'; // ERROR
import {Hidden as Hidden3} from 'export-default'; // ERROR
