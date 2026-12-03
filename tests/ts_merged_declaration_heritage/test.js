import {Duplex, type LabeledBox} from './streams';

declare const duplex: Duplex;
duplex.read() as string;
duplex.write('chunk') as boolean;
duplex.end();
duplex.write(1); // ERROR

declare const box: LabeledBox<number>;
box.value as number;
box.label as string;
box.value as string; // ERROR
