import {allowed} from './node_modules/pkg/allowed';
import {rejected} from './node_modules/pkg/rejected'; // ERROR: rejected declarations aren't included
import {allowedDeclaration} from './declarations/allowed';
import {rejectedDeclaration} from './declarations/rejected'; // ERROR
import {exportedFallback} from 'dual-exports/widget';

allowed as number;
allowedDeclaration as number;
exportedFallback as number;

allowed as string; // ERROR
allowedDeclaration as string; // ERROR
exportedFallback as string; // ERROR: resolves through default -> widget.js.flow
packageGlobal; // ERROR: globals from rejected declarations aren't included
