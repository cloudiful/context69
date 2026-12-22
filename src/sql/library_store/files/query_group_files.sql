SELECT f.id, f.filename, f.media_type, f.ingest_status, f.size_bytes,
       f.created_at, f.ingested_at, f.source_released_at, f.source_uri, f.external_id,
       f.delete_source_after_processing,
       (SELECT l.document_id FROM context69.library_file_documents l
        WHERE l.group_id = f.group_id AND l.file_id = f.id
        ORDER BY l.sort_order, l.document_id LIMIT 1) AS first_document_id
FROM context69.library_files f
WHERE f.group_id = $1
  AND ($2::uuid[] IS NULL OR f.id = ANY($2))
  AND ($3::text IS NULL OR f.ingest_status = $3)
  AND ($4::text IS NULL OR lower(split_part(f.media_type, ';', 1)) = lower($4))
  AND ($5::timestamptz IS NULL OR f.ingested_at < $5)
  AND ($6::text IS NULL OR strpos(lower(f.filename), lower($6)) > 0)
  AND ($7::timestamptz IS NULL OR (f.created_at, f.id) < ($7, $8::uuid))
  AND ($9::boolean IS NULL OR $9 = EXISTS (
      SELECT 1 FROM context69.library_file_documents l
      JOIN context69.documents d ON d.id = l.document_id AND d.group_id = f.group_id
      JOIN LATERAL (
          SELECT v.body_text FROM context69.document_versions v
          WHERE v.document_id = d.id AND v.record_hash = d.record_hash
          ORDER BY v.id DESC LIMIT 1
      ) current_version ON true
      WHERE l.group_id = f.group_id AND l.file_id = f.id
        AND strpos(current_version.body_text, '<!-- image -->') > 0
  ))
ORDER BY f.created_at DESC, f.id DESC
LIMIT $10
