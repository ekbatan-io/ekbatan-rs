# Java's UUID order

`input.txt`: 400 UUIDs from a seeded generator (any bits, version 4, version-7 shaped with any
time, and halves at the sign boundaries). `sorted_by_java.txt`: the same, sorted by Java 25's
`Collections.sort` on `java.util.UUID` (`UUID.compareTo`, the order of Java Ekbatan's `Id` and
`ShardedId`), with this program:

```java
import java.nio.file.*; import java.util.*;
public class Sort { public static void main(String[] a) throws Exception {
  List<UUID> l=new ArrayList<>(); for (String s: Files.readAllLines(Path.of(a[0]))) if(!s.isBlank()) l.add(UUID.fromString(s));
  Collections.sort(l); for (UUID u: l) System.out.println(u); } }
```

`java Sort.java input.txt > sorted_by_java.txt`. `ekbatan/tests/java_ids.rs` sorts the input as
`Id` and as `ShardedId` and expects this file.
