import {cwd, URLConstructor} from 'node:child_process';
import {instance, constructor} from './importer';

cwd.href as string;
cwd.href as number; // ERROR
new URLConstructor('x').href as string;

instance.a as number;
instance.a as string; // ERROR
constructor.s as string;
new constructor().a as number;
