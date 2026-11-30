// $FlowExpectedError[libdef-override] Model a renderer whose React.Node includes promises.
declare type React$Node = React.JSX.Element | Promise<null> | null | void;
