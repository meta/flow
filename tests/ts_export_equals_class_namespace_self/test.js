import {Emitter} from 'emitter';
import Readable from 'readable';

class Local extends Emitter {}
new Local().on('data') as Local;
new Readable().on('data') as Readable;
new Emitter<{data: []}>().on('data');

new Local().on(1); // ERROR
