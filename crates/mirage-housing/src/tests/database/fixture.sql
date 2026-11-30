CREATE TABLE estates(land_ident INTEGER PRIMARY KEY, territory_type_id, plot_size,
  is_apartment, light_level DEFAULT 0, interior_json DEFAULT '{}', enable_ssao DEFAULT 1, exterior_json DEFAULT '{}');
INSERT INTO estates(land_ident,territory_type_id,plot_size,is_apartment,interior_json)
  VALUES (1,340,2,0,'{"renovation_row_id":18}'),(2,340,0,1,'{}'),(3,340,1,0,'{}'),(4,340,2,0,'{}'),(5,340,0,0,'{}'),(6,340,0,0,'{}');
CREATE VIEW housing_estates AS SELECT land_ident, CASE WHEN land_ident=5 THEN abs(-9223372036854775808) ELSE territory_type_id END AS territory_type_id, plot_size, is_apartment, light_level, interior_json, enable_ssao, exterior_json FROM estates;
CREATE TABLE stored(land_ident INTEGER,container_type INTEGER,slot INTEGER,placed INTEGER,catalog_id INTEGER,
  item_id DEFAULT 1, material_item_key DEFAULT 0, stain DEFAULT 0, pos_x DEFAULT 0, pos_y DEFAULT 0,
  pos_z DEFAULT 0, rotation DEFAULT 0, object_data_json DEFAULT '{}', PRIMARY KEY(land_ident,container_type,slot));
INSERT INTO stored(land_ident,container_type,slot,placed,catalog_id) VALUES
  (1,25003,0,1,1),(1,25014,0,1,1),(1,25003,1,0,1),(1,25001,0,1,1),(1,25200,0,1,1),
  (1,27001,0,1,1),(2,25001,0,1,1),(4,25003,0,1,1),(4,25003,1,1,1),(6,25003,0,1,1);
CREATE VIEW housing_furniture AS SELECT land_ident,container_type,slot,placed,
  CASE WHEN (land_ident=4 AND slot=1) OR land_ident=6 THEN abs(-9223372036854775808) ELSE catalog_id END AS catalog_id,
  item_id,material_item_key,stain,pos_x,pos_y,pos_z,rotation,object_data_json FROM stored;
