type O = {x: number, y: O};
declare const o1: O;
const o2 = {
  x: 0,
  y: o1,
};

module.exports = o2; // recursive object type
