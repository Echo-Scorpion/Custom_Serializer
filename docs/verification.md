# Verification plan

[Project scope](https://github.com/Echo-Scorpion/Custom_Serializer/issues/1) covers the public interfaces below. Each test exercises an observable result using synthetic data.

| Interface | Detects | Outside its scope |
| --- | --- | --- |
| Record definition and derive | Invalid declarations, loss of field identity or meaning | Producer business rules |
| Typed encode and decode | Wrong values, malformed input, excess allocation requests, incompatible schemas | Authorization and transport |
| Frame inspection and borrowed reads | Wrong offsets, lifetime or selective access behavior | Application ownership policy |
| Snapshot and delta | Stale, corrupt or misdirected updates | Upstream change tracking |
| Layout choice | Unsupported formats and loss of required constraints | Predicting time on a new machine |
| Portable vectors | Disagreement between independent language implementations | Full client integration |
| Clean consumer builds and packaging | Missing dependencies, feature interactions, incomplete archives | Registry ownership |

Performance comparisons use the same source values, destination ownership and validation. Report payload size alongside time. An improvement in one stage does not establish a gain for a complete application.
