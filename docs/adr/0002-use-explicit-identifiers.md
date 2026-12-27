# Stable identifiers and explicit versions

Assign numeric record and field identifiers explicitly and order fields by identifier. Keeping the descriptors in every frame costs bytes on tiny messages but allows independent readers to reject an incompatible type, null rule or semantic tag before constructing records. Renaming a field or changing its position in source must preserve its identity.
