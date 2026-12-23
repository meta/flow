//@flow
function foo() {return this.x;}

class A {
    x : number;
    static y : number;
    foo() {return this.x;} // Error: missing return annot
    static bar(this: typeof A) {return this.y;} // Error: missing return annot
}

let z = () => { return this };

let o = {
    foo() { return this; } // Error: missing return annot
}

let f = function () { return this.x }
