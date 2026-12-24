abstract class BadPrivateAbstract {
  private abstract 'priv-prop': number; // ERROR: abstract private member
  private abstract 0(): void; // ERROR: abstract private member
}
