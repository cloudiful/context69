SELECT DISTINCT staged.id AS "id!"
FROM context69.search_registry_entries AS r
CROSS JOIN LATERAL unnest(r.staged_ids) AS staged(id)
WHERE r.phase = 'staging'
  AND r.staged_ids && $1::uuid[]
  AND staged.id = ANY($1::uuid[])
  AND NOT EXISTS (
      SELECT 1
      FROM context69.library_deleted_entities AS d
      WHERE d.file_id = r.file_id
  )
