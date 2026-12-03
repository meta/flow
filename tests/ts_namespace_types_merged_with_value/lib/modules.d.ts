// A namespace with only types merges with a value of the same name
declare module "crypto-like" {
    const webcrypto: webcrypto.Crypto;
    namespace webcrypto {
        interface Crypto {
            subtle: number;
        }
        interface CryptoKey {
            algorithm: string;
        }
    }
    function isCryptoKey(object: unknown): object is webcrypto.CryptoKey;
}

declare const globalValue: globalValue.Shape;
declare namespace globalValue {
    interface Shape {
        size: number;
    }
}
