# Opt in to additive upgrades

Decoding is strict by default. An explicit upgrade may supply missing values for new optional fields appended after an unchanged descriptor prefix. Refusing to silently discard newer fields protects read-modify-write clients, which would otherwise erase information they do not understand.
