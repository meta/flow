//@flow
// The spread of a union with the same named type twice is resolved
// after both of its members.
type LiterallyAnyObject = {
  thisFieldIsMissing: true,
};                     

type WrapperType = {
  object: LiterallyAnyObject | null | LiterallyAnyObject,
}

const prevPagers: WrapperType = {
  object: null
};

const x: LiterallyAnyObject = {
  ...prevPagers.object, // Error
};
