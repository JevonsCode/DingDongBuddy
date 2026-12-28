-- Rank once per refresh. Only ids and counters are kept across pages.
-- The latest event is still the head for paging and acknowledgements.
WITH ranked AS (
    SELECT a.id, a.stamp,
           row_number() OVER session AS position,
           min(a.seen) OVER session AS seen,
           sum(coalesce(x.repeats, 1)) OVER session AS repeats,
           count(*) OVER session AS entries,
           first_value(CASE WHEN a.seen=0 AND r.kind='attention' THEN a.id END) OVER (
               PARTITION BY s.client, s.conversation, CASE WHEN s.id IS NULL THEN a.id END
               ORDER BY coalesce(a.seen=0 AND r.kind='attention',0) DESC, a.stamp DESC, a.id DESC
           ) AS request_id
    FROM activity a
    LEFT JOIN activity_session_events s ON s.id=a.id AND ?1
    LEFT JOIN reminder_events r ON r.id=a.id
    LEFT JOIN activity_context x ON x.id=a.id
    WINDOW session AS (
        PARTITION BY s.client, s.conversation, CASE WHEN s.id IS NULL THEN a.id END
        ORDER BY a.stamp DESC, a.id DESC
        ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING
    )
)
SELECT id, stamp, seen, repeats, entries, request_id
FROM ranked
WHERE position=1
  AND (?2=0 OR (?2=1 AND request_id IS NOT NULL) OR (?2=2 AND NOT seen))
ORDER BY (request_id IS NOT NULL) DESC, stamp DESC, id DESC
