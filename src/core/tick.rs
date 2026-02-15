// Tick configuration and OrderIdGenerator
// Implementation will follow after tests (TDD Red phase)

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn test_order_id_format() {
        let id_gen = OrderIdGenerator::new();
        let id = id_gen.next_id();
        // Must match "{digits}_{digits}" pattern
        let parts: Vec<&str> = id.split('_').collect();
        assert_eq!(parts.len(), 2, "ID must have exactly one underscore: {}", id);
        assert!(parts[0].chars().all(|c| c.is_ascii_digit()), "Prefix must be digits: {}", id);
        assert!(parts[1].chars().all(|c| c.is_ascii_digit()), "Suffix must be digits: {}", id);
        assert!(id.len() <= 36, "ID must fit in 36 chars, got {}: {}", id.len(), id);
    }

    #[test]
    fn test_order_id_monotonic() {
        let id_gen = OrderIdGenerator::new();
        let (_, counter1) = id_gen.next_raw();
        let (_, counter2) = id_gen.next_raw();
        assert!(counter2 > counter1, "Counter must be monotonically increasing");
    }

    #[test]
    fn test_order_id_unique() {
        let id_gen = OrderIdGenerator::new();
        let ids: HashSet<String> = (0..1000).map(|_| id_gen.next_id()).collect();
        assert_eq!(ids.len(), 1000, "All 1000 IDs must be unique");
    }
}
