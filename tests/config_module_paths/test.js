import {fromSrc} from '@app/main';
import {fromFramework} from '@app/fw';
import {fromUtils} from '@app/util';
import {fromUi} from '@app/ui/Button';
import {shadowed} from '@app/ui/only_in_src'; // ERROR: must not fall through from `@app/ui/*` to `@app/*`
import {fromExact} from '@app/exact';
import styles from '@styles/app';
import {fromNodeModules} from 'fallback/pkg';
import {fromCatchall} from 'bare';
import {fromLocal} from './local';
import missing from '@app/does-not-exist'; // ERROR: cannot-resolve-module

fromSrc as 'src';
fromSrc as number; // ERROR
fromFramework as 'framework';
fromFramework as number; // ERROR
fromUtils as 'utils';
fromUtils as number; // ERROR
fromUi as 'ui';
fromUi as number; // ERROR
shadowed;
fromExact as 'exact';
fromExact as number; // ERROR
styles['btn'] as string;
styles['btn'] as number; // ERROR
fromNodeModules as 'nm';
fromNodeModules as number; // ERROR
fromCatchall as 'catchall';
fromCatchall as number; // ERROR
fromLocal as 'local';
fromLocal as number; // ERROR
missing;
