import {Buf, concat} from 'buffer-like';
import type {Buf as BufT} from 'buffer-like';
import {Point} from './exporter';
import type {Point as PointT, Late} from './exporter';
import type {Shadowed} from 'shadowed';

const b: BufT = Buf.from('x');
b.length as number;
b.length as string; // ERROR
concat([b]) as BufT;

declare const s: Shapes.Exported.Square;
s.side as number;
s.side as string; // ERROR
new Shapes.Exported.Square(1) as Shapes.Square;
({radius: 1}) as Shapes.Exported.Circle;
({radius: 'x'}) as Shapes.Exported.Circle; // ERROR

const p: PointT = new Point(1);
p.x as number;
p.x as string; // ERROR
'x' as Late;
1 as Late; // ERROR

'ascii' as Encodings.Encoding;
'x' as Encodings.Encoding; // ERROR

({s: ''}) as Shadowed; // ERROR
({s: ''}) as Shadowing.Exported.Shadowed; // ERROR
