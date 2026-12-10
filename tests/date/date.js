var d = new Date(0);
var x:string = d.getTime(); // expect error

var y:number = d; // expect error

// valid constructors
new Date();
new Date(1234567890);
new Date('2015/06/18');
new Date(2015, 6);
new Date(2015, 6, 18);
new Date(2015, 6, 18, 11);
new Date(2015, 6, 18, 11, 55);
new Date(2015, 6, 18, 11, 55, 42);
new Date(2015, 6, 18, 11, 55, 42, 999);

// invalid constructors
new Date({});
new Date(2015, '6');
new Date(2015, 6, '18');
new Date(2015, 6, 18, '11');
new Date(2015, 6, 18, 11, '55');
new Date(2015, 6, 18, 11, 55, '42');
new Date(2015, 6, 18, 11, 55, 42, '999');
new Date(2015, 6, 18, 11, 55, 42, 999, 'hahaha');
new Date('2015', 6);

var b:boolean = d > 0; // expect error
var n1:number = d - 12; // expect error
var n2:number = d & 255; // expect error
var n3:number = d + 12; // expect error
var b1:boolean = d > d; // ok
declare const pd: Partial<Date>;
var b2: boolean = pd > pd; // expect error
