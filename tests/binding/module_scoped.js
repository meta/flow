arguments; // error: cannot-resolve-name
eval("");
eval(1); // error: number ~> string
eval as number; // error: function ~> number
