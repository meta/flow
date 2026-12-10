interface ResolvedLower {}

interface RequiredBase {
  baseFirst: string;
  baseSecond: number;
}

interface RequiredMixin {
  mixinFirst: string;
  mixinSecond: number;
}

interface RequiredInterface extends RequiredBase, RequiredMixin {
  ownFirst: string;
  ownSecond: number;
}

interface IncompatibleLower {
  baseFirst: number;
  baseSecond: string;
  mixinFirst: number;
  mixinSecond: string;
  ownFirst: number;
  ownSecond: string;
}

interface CompatibleLower extends RequiredInterface {
  extra: boolean;
}

declare const resolvedLower: ResolvedLower;
declare const incompatibleLower: IncompatibleLower;
declare const compatibleLower: CompatibleLower;

// ESLint CustomRuleDefinitionType pattern: generic intersection satisfying interface bound
type TestExclude<T, U> = T extends U ? never : T;
type TestOmit<T, K extends keyof any> = { [P in TestExclude<keyof T, K>]: T[P] };

interface RuleDefinitionTypeOptions {
  LangOptions: { a: number };
  Code: { b: string };
  RuleOptions: unknown[];
  Visitor: { c: boolean };
  Node: unknown;
  MessageIds: string;
  ExtRuleDocs: unknown;
}

interface CustomRuleTypeDefinitions {
  RuleOptions: unknown[];
  MessageIds: string;
  ExtRuleDocs: unknown;
}

interface RuleDefinition<Options extends RuleDefinitionTypeOptions = RuleDefinitionTypeOptions> {
  create(context: Options['Code']): Options['Visitor'];
}

type CustomRuleDefinitionType<
  LanguageSpecificOptions extends TestOmit<
    RuleDefinitionTypeOptions,
    keyof CustomRuleTypeDefinitions
  >,
  Options extends Partial<CustomRuleTypeDefinitions> = {},
> = RuleDefinition<
  LanguageSpecificOptions & Required<Options & TestOmit<CustomRuleTypeDefinitions, keyof Options>>
>;

// Callable interface extending a base interface (`super_` is `IntersectionT(Base, FunProtoT)`)
interface CallableBase {
  a: number;
}
interface CallableWithBase extends CallableBase {
  (): void;
}

// Optional interface property must not be vacuously satisfied by an unrelated intersection branch
interface WithOptional {
  opt?: { a: number };
  req1: string;
  req2: boolean;
}

// Interface extending a class checks class members structurally and skips overridden members
declare class ClassSuper {
  base: number | string;
  keep: boolean;
}
interface InterfaceOverClass extends ClassSuper {
  base: number;
  extra: string;
}

// TS helpers for adversarial regression checks
interface TsTag<U> {
  tag?: U;
}
interface TsEmptyTarget {
  foo: number;
}
declare abstract class TsAbstractBase {
  abstract foo(): void;
}
interface TsConcreteCtor {
  new (): TsAbstractBase;
  tag: number;
}
interface TsWrapperBase<T> {
  value: T;
}
interface TsWrapper<T> extends TsWrapperBase<T> {}
type TsOpenObj = { a: number };
declare class TsGenStatic<T> {
  static create: number;
  x: T;
}
