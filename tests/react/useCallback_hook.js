import React from 'react';

{
  React.useCallback(); // Error: function requires another argument.
}

{
  const callback = React.useCallback(() => 123, []);
  const num: number = callback();
  const str: string = callback();// Error: number is incompatible with string.
}

{
  const callback = React.useCallback((num: number, str: string) => {
    num as number;
    str as string;
  }, []);
  callback(123, 'abc'); // Ok
  callback(true); // Error: function requires another argument.
  callback('123', 'abc'); // Error: string is incompatible with number.
}

{
  React.useCallback(() => 123); // Error: missing deps
  React.useCallback(() => 123, null); // Error: null deps
}
