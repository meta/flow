declare const any: any;

(any as React.ElementRef<'foo'>).yep1; // OK
(any as React.ElementRef<'foo'>).yep2; // Error
(any as React.ElementRef<'foo'>).nope; // Error
(any as React.ElementRef<'bar'>).yep1; // Error
(any as React.ElementRef<'bar'>).yep2; // OK
(any as React.ElementRef<'bar'>).nope; // Error
(any as React.ElementRef<'baz'>).nope; // Error: 'baz' is not an intrinsic element
(any as React.RefOf<'foo'>).yep1; // OK
(any as React.RefOf<'baz'>).nope; // Error: 'baz' is not an intrinsic element
