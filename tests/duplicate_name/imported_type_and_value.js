// An import of a type and an import of a value cannot bind the same name, as in TS.
import type {A} from './exported_type_and_var';
import {A} from './exported_class_and_interface'; // ERROR
import * as B from './exported_type_and_var';
import type {B} from './exported_type_and_var'; // ERROR
