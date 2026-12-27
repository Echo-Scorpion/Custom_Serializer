# Validate fixed records on access when using an index

A fixed-width index can prove the size of every slot from the header, schema and total payload length. A lookup then checks the selected record without visiting unrelated records. Applications that commit the entire batch must use eager decoding or handle every result from the iterator. A column view checks every column at creation because its value iterator is infallible.
