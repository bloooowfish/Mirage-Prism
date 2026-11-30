use crate::assets::exd_fast::ExhLang;
use crate::catalog::search::{fold_text, infer_furniture_sub_tags_for_langs};
use crate::catalog::types::{CatalogRole, FurnitureSubTags, PlacementCategory, SpecialBehavior};
use crate::housing_scene::ids::ZoneScope;

const S: u16 = CatalogRole::Structure.bit();
const W: u16 = CatalogRole::WindowsDrapes.bit();
const L: u16 = CatalogRole::Lighting.bit();
const B: u16 = CatalogRole::SeatingBeds.bit();
const T: u16 = CatalogRole::TablesStorage.bit();
const N: u16 = CatalogRole::NatureGreenery.bit();
const F: u16 = CatalogRole::WallFabric.bit();
const P: u16 = CatalogRole::FoodProps.bit();
const U: u16 = CatalogRole::FunctionalNpc.bit();
const YS: u16 = CatalogRole::YardStructure.bit();
const YF: u16 = CatalogRole::YardFlora.bit();
const YW: u16 = CatalogRole::YardWaterStone.bit();
const YL: u16 = CatalogRole::YardLighting.bit();
const YB: u16 = CatalogRole::YardSeatingDining.bit();
const YD: u16 = CatalogRole::YardDecor.bit();
const YU: u16 = CatalogRole::YardUtility.bit();

/// Input metadata for pure-CPU furniture role classification.
#[derive(Clone, Copy, Debug)]
pub struct RoleClassifyInput<'a> {
    pub domain: ZoneScope,
    pub catalog_id: u16,
    pub category: PlacementCategory,
    pub special: SpecialBehavior,
    pub has_sgb_light: bool,
    pub has_lightshaft: bool,
    pub name: &'a str,
    pub name_lang: ExhLang,
    pub alias_name: &'a str,
    pub alias_lang: Option<ExhLang>,
}

/// Clean-room FFXIV 7.58 indoor furniture `catalog_id -> role_mask` table, sorted by `catalog_id`.
///
/// Bit legend: `S`=Structure, `W`=WindowsDrapes, `L`=Lighting, `B`=SeatingBeds, `T`=TablesStorage,
/// `N`=NatureGreenery, `F`=WallFabric, `P`=FoodProps, `U`=FunctionalNpc.
#[rustfmt::skip]
pub const INDOOR_758_ROLES: &[(u16, u16)] = &[
    (1,T),(2,T),(3,T),(4,B),(5,B),(6,B),(7,T),(8,T),(9,T),(10,U),(11,L),(12,F),(13,B),(14,F),
    (15,B),(16,P),(17,N),(18,B),(19,T|U),(20,F),(21,F),(22,U),(23,U),(24,U),(25,F),(26,F),(27,F),
    (28,S),(29,S),(30,F),(31,P),(32,F),(33,T),(34,T),(35,T),(36,T),(37,U),(38,U),(39,U),(40,F),
    (41,F),(42,F),(43,U),(44,U),(45,U),(46,F),(47,F),(48,F),(49,N),(50,N),(51,N),(52,L),(53,B),
    (54,S),(55,S),(56,S),(57,S),(58,F),(59,F),(60,L),(61,B),(62,B),(63,B),(64,S),(65,P),(66,P),
    (67,T),(68,B),(69,T|N),(70,F|P),(71,P),(72,S|L),(73,S|L),(74,P),(75,T),(76,T),(77,B),(78,T),
    (79,B),(80,T),(81,T),(82,L),(83,L),(84,L),(85,L),(86,T),(87,T),(88,B),(89,T),(90,T),(91,S),
    (92,N),(93,F),(94,T),(95,T),(96,T),(97,B),(98,T),(99,T),(100,S),(101,N),(102,L),(103,T),
    (104,B),(105,L),(106,L),(107,P),(108,L),(109,P),(110,P),(111,P),(112,L),(113,L),(114,L),
    (115,L),(116,F),(117,B|T),(118,T|U),(119,T),(120,T),(121,B),(122,F),(123,B|T),(124,T|U),
    (125,T),(126,T),(127,B),(128,T),(129,B|T),(130,T|U),(131,T),(132,T),(133,B),(134,T),(135,F),
    (136,T),(137,B),(138,S),(139,F),(140,T),(141,B),(142,B),(143,N),(144,N),(145,N),(146,L),
    (147,L),(148,L),(149,N),(150,N),(151,N),(152,F),(153,F),(154,T),(155,B),(156,B),(157,B),
    (158,B),(159,B),(160,B),(161,B),(162,T),(163,T),(164,T),(165,T),(166,T),(167,T),(168,T),
    (169,T),(170,T),(171,T),(172,T),(173,T),(174,T),(175,T),(176,T),(177,T),(178,T),(179,T),
    (180,T),(181,T),(182,T),(183,F),(184,P),(185,F),(186,F),(187,B),(188,T),(189,B),(190,S),
    (191,L),(192,F),(193,B),(194,P),(195,N),(196,T),(197,B),(198,T),(199,B),(200,T),(201,F),
    (202,F),(203,L),(204,F),(205,F),(206,F),(207,U),(208,S),(209,F),(210,U),(211,F),(212,F),
    (213,F),(214,F),(219,P),(220,N),(221,N),(222,N),(223,F),(224,F),(225,U),(226,U),(227,U),
    (228,U),(229,U),(230,T|F),(231,P),(232,P),(233,P),(234,P),(235,P),(236,P),(237,B),(238,P),
    (239,P),(240,P),(241,P),(242,P),(243,U),(244,F),(245,U),(246,U),(247,U),(248,T),(249,P),
    (250,P),(251,P),(252,P),(253,P),(254,P),(255,P),(256,P),(257,P),(258,F),(259,F),(260,N),
    (261,P),(262,S|L),(263,S|T),(264,N),(265,N),(266,P),(267,F),(268,T),(269,S|N),(270,L),(271,L),
    (272,B),(273,F),(274,B),(275,S),(276,B),(277,B),(278,B),(279,B),(280,B),(281,B),(282,B),
    (283,B),(284,N),(285,U),(286,T),(287,T),(288,T),(289,P),(290,P),(291,P),(292,P),(293,P),
    (294,F|P),(295,F),(296,F|P),(297,N|F),(298,T|F),(299,F),(300,F),(301,F),(302,F),(303,B),
    (304,B),(305,B),(306,T|U),(307,L|T|U),(308,T),(309,T),(310,P),(311,P),(312,P),(313,P),(314,P),
    (315,F),(316,F),(317,F),(318,F),(319,L),(320,B),(321,P),(322,P),(323,N),(324,F),(325,N),
    (326,S|F),(328,T),(329,B),(330,T),(331,P),(332,P),(333,P),(334,P),(335,P),(336,P),(337,F),
    (338,P),(339,P),(340,P),(341,P),(342,T),(343,L),(344,P),(345,P),(346,P),(347,P),(348,T|F),
    (349,F),(350,S),(351,T),(352,T|N),(355,P),(356,S),(357,T),(358,P),(359,P),(360,P),(361,P),
    (362,P),(363,P),(364,P),(365,L|N),(366,L|N),(367,L|N),(368,F),(369,P|U),(370,U),(372,S|T),
    (373,S|T),(374,T),(375,T),(376,P),(377,T),(378,T),(379,T),(380,F),(381,T),(382,T),(383,B),
    (384,B),(385,P),(386,P),(387,P),(388,T),(389,P),(390,N|P),(391,P),(392,P),(393,T|U),(394,P),
    (395,U),(396,T|U),(397,T),(398,P),(399,P),(400,P),(401,F),(402,T),(403,P),(404,B),(405,S),
    (406,B),(407,B),(408,B),(409,B),(410,L),(411,P),(412,T),(413,P),(414,P),(415,P),(416,F),
    (417,F),(418,F),(419,L),(420,B),(421,T),(422,F),(423,P),(424,F),(425,L),(426,L|P),(427,P),
    (429,F),(430,F),(431,F),(432,F),(433,F),(434,F),(436,F),(438,L),(439,L),(440,U),(443,N),
    (444,N),(445,N),(446,F),(447,T),(448,N),(449,P),(450,P),(451,P),(452,P),(453,L),(454,L),
    (455,W),(456,L|N),(457,P),(458,B),(459,L),(460,F),(461,F),(462,L),(463,T),(464,T),(465,P),
    (466,P),(467,P),(468,T),(469,L),(470,F),(471,P),(472,P),(473,P),(474,P),(475,P),(476,U),
    (477,P),(478,F),(479,F),(480,S),(481,P),(482,P),(483,P),(484,B),(486,F),(487,P),(488,P),
    (489,P),(490,F),(491,L),(492,L),(493,T),(494,S|N),(495,T),(496,F),(497,F),(498,S|T),(499,S|T),
    (500,U),(501,P),(502,P),(503,T),(504,B),(505,P),(506,P),(507,N|F),(508,P),(509,P),(510,N|P),
    (511,P),(512,P),(513,P),(514,P),(515,B),(516,B),(517,B),(518,T),(519,L),(520,F),(521,U),
    (522,U),(523,U),(524,S),(525,F),(526,F),(527,F),(528,N),(529,F|P),(530,F|P),(531,P),(532,T),
    (533,S),(534,P),(535,P),(536,F),(537,F),(538,P),(539,P),(540,P),(541,P),(542,P),(543,P),
    (544,P),(545,F),(546,F),(547,P),(548,B),(549,S|T),(550,S),(551,F),(552,P),(553,P),(554,L),
    (555,P),(556,P),(557,P),(559,P),(560,F),(561,W|L),(562,T),(563,B),(564,T),(565,B),(567,F),
    (568,L),(571,F),(572,B),(573,L),(574,F),(575,T),(576,B),(577,L|T),(578,B),(579,T),(580,T),
    (581,T),(582,T),(583,B),(584,B),(585,T),(586,T),(587,T|U),(588,S),(589,F),(590,N),(591,L),
    (593,P),(594,P),(595,L),(596,F),(597,P),(598,N),(599,P),(600,N),(601,P),(602,F),(603,F),
    (604,P),(605,P),(606,F),(607,P),(609,P),(610,N|P),(611,F),(612,P),(613,P),(614,W),(615,W|L),
    (616,N),(617,N),(618,N),(619,N),(620,N),(621,F),(622,N|F),(623,F),(624,F),(625,F),(626,B),
    (627,L),(628,P),(629,L),(630,P),(631,S),(632,F),(633,P),(634,T),(635,B),(636,P),(637,F),
    (638,F),(639,P),(640,P),(641,P),(642,P),(643,P),(644,P),(645,S),(646,T),(647,P),(648,S|T),
    (649,T),(650,T),(651,T),(652,N),(653,P),(654,T|U),(655,F),(656,T),(658,S),(659,L),(660,P),
    (661,S),(662,P),(663,B),(664,L),(667,L),(668,T),(669,T),(670,F),(671,T),(672,T),(673,L|N),
    (674,L|N),(675,U),(676,S),(677,S),(678,S),(679,F),(680,L),(681,L|T|U),(682,L|N),(683,L|N),
    (684,S),(685,U),(686,U),(687,U),(688,P),(689,P),(690,L),(691,F),(692,P),(693,P),(694,P),
    (695,F),(696,P),(697,S),(698,P),(699,P),(700,T),(701,T),(702,U),(703,T|P),(704,T),(705,F),
    (706,P|U),(707,F),(708,P),(709,F),(710,F),(711,T),(712,F|U),(713,P),(714,P),(715,L),(716,T),
    (717,S|T),(718,S),(719,S),(720,P),(721,T),(722,B),(723,T),(724,T),(725,N),(726,N),(727,P),
    (729,F),(730,P),(731,P),(732,U),(733,U),(734,U),(735,U),(736,U),(737,U),(738,U),(739,U),
    (740,U),(741,N),(742,F),(743,F),(744,N|P),(745,F),(746,P),(747,T|P),(748,F),(749,L),(750,P),
    (751,L|P),(752,P),(753,P),(754,N),(755,T|U),(756,P),(757,L),(758,S|W|L),(759,P),(760,U),
    (761,U),(762,U),(763,U),(764,U),(765,B),(766,L),(767,P),(768,U),(769,U),(770,U),(771,U),
    (772,U),(774,F),(775,P),(776,P),(777,U),(778,P),(779,F),(780,N),(781,F),(782,P),(783,F),
    (784,P),(785,F),(786,N|P),(787,P),(788,L),(789,P),(790,P),(791,P),(792,N),(793,W|L),(794,P),
    (795,T),(796,P),(797,P),(798,T),(799,T),(800,B),(801,P),(802,P),(803,P),(804,P),(805,P),
    (806,P),(807,T),(808,S),(809,S|F),(810,S|F),(811,F),(812,B),(813,P),(814,P),(815,P),(816,P),
    (817,P),(818,P),(819,W|L),(820,P),(821,P),(822,P),(823,P),(824,P),(825,P),(826,T),(827,N),
    (828,T|U),(829,F),(830,S),(831,S),(832,S),(833,S),(834,P),(835,P),(836,P),(837,P),(838,T),
    (839,P),(840,T|F),(841,T),(842,P),(843,L),(844,P),(845,F),(846,T|N),(847,P),(848,U),(849,B),
    (850,L|P),(851,P),(852,P),(853,P),(854,F),(855,F),(856,P),(857,U),(858,U),(859,U),(860,U),
    (861,L),(862,L),(863,S|F),(864,S),(865,W),(866,P),(867,F),(868,P),(869,P),(870,T),(871,W|L),
    (872,S),(874,B),(878,N),(879,T|U),(880,T|U),(881,P),(884,P),(885,F),(886,F),(887,F),(888,P),
    (889,P),(890,P),(891,P),(892,P),(893,P),(894,P),(895,P),(896,F),(897,F),(898,F),(899,F),
    (900,F),(901,F),(902,L),(903,L),(904,L),(905,F),(906,F),(907,F),(908,F),(909,F),(910,F),
    (911,P),(912,P),(914,P),(915,P),(916,P),(917,P),(918,F),(919,P),(920,F),(921,N),(922,W|L),
    (923,T),(924,P),(925,P),(926,P),(927,N),(928,F),(929,P),(930,P),(931,P),(932,T|F),(933,P),
    (934,P),(935,P),(936,F),(937,P),(938,S),(939,P),(940,P),(941,P),(942,P),(943,P),(944,N),
    (945,L|N),(946,L),(947,N),(948,N),(949,L),(950,F),(954,T|P),(955,S),(956,T|P),(957,F),(958,F),
    (959,F),(960,F),(961,F),(962,P),(963,S|T),(964,T),(965,T|P),(966,T),(967,L),(968,B),(969,T),
    (970,B),(971,L|N),(972,T),(973,B),(974,N|P),(975,P),(976,L),(977,P),(978,T),(979,N),(981,B),
    (984,P),(985,P),(986,F),(987,P),(988,P),(989,S),(990,T),(991,P),(992,P),(993,N),(994,P),
    (995,P),(996,F),(997,F),(998,P),(999,F),(1003,P),(1004,S|F),(1007,S|T),(1008,F),(1009,T),
    (1010,F),(1011,F),(1012,B),(1013,P),(1014,S|T),(1015,F),(1017,P),(1018,T),(1019,S|N),(1020,N),
    (1021,S),(1022,P),(1023,F),(1024,P),(1025,B),(1026,P),(1027,P),(1028,P),(1029,P),(1030,P),
    (1031,P),(1032,P),(1033,P),(1034,P),(1035,S),(1036,W|L),(1037,P),(1038,W|L),(1039,F),
    (1040,S|B),(1041,P),(1042,P),(1043,F),(1044,P),(1045,T),(1046,B),(1047,P),(1048,T),(1049,W),
    (1050,B),(1051,S|L|N),(1052,N),(1053,P),(1054,S),(1055,S),(1056,S),(1057,S),(1058,S),(1059,S),
    (1060,L),(1061,B),(1062,F),(1063,P),(1064,P),(1065,F),(1066,L),(1067,F),(1068,P),(1069,P),
    (1070,F),(1071,P),(1072,N),(1073,P),(1074,S),(1075,S),(1076,P),(1077,P),(1078,P),(1079,P),
    (1080,T),(1081,S),(1082,T|U),(1083,P),(1084,P),(1085,L),(1086,B),(1087,S|N),(1088,P),(1089,P),
    (1090,P),(1091,W),(1092,T),(1093,S),(1094,P),(1095,T),(1096,B),(1098,L|T),(1099,L|T),(1100,F),
    (1101,L|T|P),(1102,L|T),(1103,L|T),(1104,L|T),(1105,L|T),(1106,S),(1107,P),(1108,P),(1109,F),
    (1110,F),(1111,F),(1112,F),(1113,F),(1114,F),(1115,F),(1116,F),(1117,F),(1118,P),(1119,N|F),
    (1120,P),(1121,P),(1122,S|T),(1123,F),(1124,P),(1125,F),(1126,P),(1127,L),(1128,P),(1129,P),
    (1130,P),(1131,P),(1132,P),(1133,N),(1134,T),(1135,F),(1136,F),(1137,P),(1138,T),(1139,L|T|P),
    (1140,P),(1141,F),(1142,S|W),(1143,S|W),(1144,F),(1145,P),(1146,S),(1147,P),(1148,F),(1149,T),
    (1150,T),(1151,L|T),(1152,F),(1153,P),(1154,T),(1155,P),(1156,S|B),(1157,P),(1158,T),(1159,P),
    (1160,F),(1161,T),(1162,T),(1163,T),(1164,T),(1165,T),(1166,T),(1167,F),(1168,P),(1169,P),
    (1170,F),(1171,F),(1172,F),(1173,F),(1174,U),(1175,T),(1176,N|F),(1177,F),(1178,B),(1179,P),
    (1180,N),(1181,S),(1182,L),(1183,B),(1184,T|U),(1185,L|P),(1186,F),(1187,P),(1188,P),(1189,P),
    (1190,W),(1191,S|P),(1192,T),(1193,P),(1194,W|L),(1195,S|T),(1196,L),(1197,F),(1198,F),
    (1199,T),(1200,T),(1201,P),(1202,T),(1203,L),(1204,F),(1205,P),(1206,T),(1207,F),(1208,F),
    (1209,S),(1210,S),(1211,P),(1212,P),(1213,N),(1214,T),(1215,L),(1216,S),(1217,F),(1218,F),
    (1219,B),(1220,P),(1221,B),(1222,P),(1223,W|N),(1224,S|L),(1225,S|T),(1226,F),(1227,F),
    (1228,F),(1229,F),(1230,F),(1231,F),(1232,F),(1233,F),(1234,F),(1235,F|P),(1236,S|T),
    (1237,W|L),(1238,S),(1239,W|L),(1240,N),(1241,P),(1242,S),(1244,B),(1245,T),(1246,P),(1247,P),
    (1248,T),(1249,S),(1250,F),(1251,N),(1252,S),(1253,F),(1254,S|W|L),(1256,L),(1257,F),
    (1258,W|L),(1259,S|L),(1260,F),(1261,T),(1262,T),(1263,B),(1264,T),(1265,P),(1266,F),(1267,F),
    (1268,P),(1269,P),(1270,P),(1271,P),(1272,F),(1273,F),(1274,F),(1275,F),(1276,P),(1277,P),
    (1278,P),(1279,P),(1280,S),(1281,T),(1282,P),(1283,L),(1285,S),(1286,F),(1287,P),(1288,P),
    (1289,P),(1290,B),(1291,S|F),(1292,F),(1293,F),(1294,T),(1295,B),(1296,T),(1297,F),
    (1298,L|T|U),(1299,W),(1300,T|U),(1301,T),(1302,F),(1303,L),(1304,F),(1305,S),(1306,S),
    (1307,S),(1308,L),(1309,B),(1310,T),(1311,P),(1312,F),(1313,F),(1314,F),(1315,F),(1316,F),
    (1317,F),(1318,F),(1319,F),(1320,F),(1321,F),(1322,F),(1323,F),(1324,F),(1325,F),(1326,F),
    (1327,F),(1328,F),(1329,F),(1330,F),(1331,F),(1332,T),(1333,N),(1334,S|L),(1335,B),(1336,P),
    (1337,N),(1338,W|L),(1339,P),(1340,P),(1341,P),(1342,P|U),(1343,P|U),(1344,P),(1345,B),
    (1346,S),(1347,S),(1348,S),(1349,F),(1350,F),(1351,L),(1352,S),(1353,B),(1354,B),(1355,T),
    (1356,L),(1357,S|T),(1358,F),(1359,T),(1360,P),(1362,P),(1363,T),(1364,F),(1365,F),(1366,F),
    (1367,F),(1368,P),(1369,F),(1370,P),(1371,F),(1372,U),(1373,U),(1374,U),(1375,U),(1376,N),
    (1377,N),(1378,S),(1379,L),(1380,T),(1381,P),(1382,L|T),(1383,W|L),(1384,S),(1385,S),
    (1386,L|N),(1387,L),(1388,W|L),(1389,N),(1390,B),(1391,L),(1392,T),(1393,P),(1394,P),
    (1395,T|U),(1396,L|P),(1397,L|F),(1398,L|F),(1399,B),(1400,P),(1401,T),(1402,T),(1403,B),
    (1404,P),(1405,T),(1406,S|T),(1407,S),(1408,T),(1409,T),(1410,L|T),(1411,S),(1412,P),(1413,L),
    (1414,F),(1415,P),(1416,P),(1417,P),(1418,F),(1419,F),(1420,P),(1421,B),(1422,F),(1423,P),
    (1425,F),(1426,F),(1427,F),(1428,F),(1429,F),(1430,P),(1431,P),(1432,S),(1433,S|W),(1434,S|L),
    (1435,B),(1436,T),(1437,S),(1438,S|F),(1439,P),(1440,L),(1441,F),(1442,F),(1443,B),(1444,T),
    (1445,L),(1446,B),(1447,S),(1448,L),(1449,S),(1450,P),(1451,P),(1452,P),(1453,B),(1454,T),
    (1455,F),(1456,T),(1457,W),(1458,P),(1459,F),(1460,F),(1461,F),(1462,F),(1463,F),(1464,F),
    (1465,F),(1466,F),(1467,F),(1468,F),(1469,F),(1470,F),(1471,F),(1472,F),(1473,F),(1474,F),
    (1475,F),(1476,F),(1477,F),(1478,F),(1479,F),(1480,L|F),(1481,L),(1482,F),(1483,T),(1484,F),
    (1485,F),(1486,F),(1487,L),(1488,P),(1489,B),(1490,P),(1491,F),(1492,P),(1493,S),(1494,S),
    (1495,P),(1496,F),(1497,F),(1498,F),(1499,F),(1500,F),(1501,F),(1502,P),(1503,F|P),(1504,P),
    (1505,P),(1506,S|W|L),(1507,L|F),(1508,F),(1509,F),(1510,F),(1511,F),(1512,F),(1513,T),
    (1514,P),(1515,T|U),(1516,B),(1517,S),(1518,P),(1519,L),(1520,S),(1521,B),(1522,U),(1523,P),
    (1524,T),(1525,L),(1526,L),(1527,P),(1528,L),(1529,P),(1530,S),(1531,F),(1532,F),(1533,T|U),
    (1534,F|U),(1535,B),(1536,T),(1537,W),(1538,F),(1539,S),(1540,B),(1541,P),(1542,P),(1543,F),
    (1544,P),(1545,F),(1546,B),(1547,P),(1548,L),(1549,T),(1550,B),(1551,L),(1552,F),(1555,S),
    (1556,T),(1557,S|T),(1558,T),(1559,F|P),(1560,T),(1561,P),(1562,T),(1563,B),(1564,F),(1565,T),
    (1566,F),(1567,F),(1568,F),(1569,P),(1570,P),(1571,W|L),(1572,S),(1573,T),(1574,S),(1575,P),
    (1576,P),(1577,P),(1578,P),(1579,P),(1580,P),(1581,P),(1582,P),(1583,P),(1584,P),(1585,B),
    (1586,B),(1587,B),(1588,L),(1589,T),(1590,S),(1591,T),(1592,S),(1593,W|L),(1594,S),(1595,T),
    (1596,T),(1597,T),(1598,S|F),(1599,S),(1600,W|T),(1601,P),(1602,P),(1603,P),(1604,P),(1605,P),
    (1606,P),(1607,P),(1608,P),(1609,P),(1610,P),(1611,P),(1612,P),(1613,T),(1614,P),(1615,F),
    (1616,P),(1617,F),(1618,S),(1619,S),(1620,T),(1621,P),(1622,L),(1623,F),(1624,T),(1625,B),
    (1626,P),(1627,P),(1628,F),(1629,B),(1630,T),(1631,L),(1632,S),(1633,T),(1634,T),(1635,T),
    (1636,B),(1637,S),(1638,T),(1639,B),(1640,P),(1641,F),(1642,F),(1643,B),(1644,B),(1645,T),
    (1646,L),(1647,T),(1648,B),(1649,F),(1650,P),(1651,N),(1652,T|F),(1653,S),(1654,S),(1655,S),
    (1656,S),(1657,P),(1658,F),(1659,B),(1660,F),(1661,F),(1662,F),(1663,F),(1664,F),(1665,F),
    (1666,S),(1667,P),(1668,L),(1669,P),(1670,F),(1671,P),(1672,P),(1673,P),(1674,P),(1675,P),
    (1676,F),(1677,W|L),(1678,T|U),(1679,L),(1680,F),(1681,U),(1682,U),(1683,U),(1684,U),(1685,B),
    (1686,S|L|T|U),(1687,P|U),(1688,L|U),(1689,B),(1690,T),(1691,P),(1692,F),(1693,B),(1694,F),
    (1695,P),(1696,P),(1697,P),(1698,P),(1699,F),(1700,L),(1701,B|T),(1702,W|L),(1703,S|F),
    (1704,P),(1705,P),(1706,T),(1707,F),(1708,F),(1709,F),(1710,F),(1711,F),(1712,F),(1713,F),
    (1714,F),(1715,F),(1716,F),(1717,P),(1718,P),(1719,B),(1720,F),(1721,F),(1722,S),(1723,P),
    (1724,P),(1725,P),(1726,P),(1727,F),(1728,F),(1729,F),(1730,F),(1731,F),(1732,F),(1733,P),
    (1734,P),(1735,P),(1736,P),(1737,P),(1738,P),(1739,W|B),(1740,P),(1741,S),(1742,S),(1743,B),
    (1744,B),(1745,B),(1746,T),(1747,T),(1748,T),(1749,T),(1750,P),(1751,P),(1752,F),(1753,F),
    (1754,T|U),(1755,S),(1756,P),(1758,P),(1759,P),(1760,T),(1761,S),(1762,S),(1763,P),(1764,S),
    (1765,T),(1766,T),(1767,P),(1768,P),(1769,P),(1770,P),(1771,P),(1772,P),(1773,N|P),(1774,N|P),
    (1775,P),(1778,F),(1779,F),(1780,F),(1781,F),(1782,F),(1783,F),(1784,F),(1785,F),(1786,F),
    (1787,F),(1794,S),
];

/// Binary-searches the audited 7.58 indoor role table by `catalog_id`.
pub fn lookup_indoor_758_role(catalog_id: u16) -> Option<u16> {
    INDOOR_758_ROLES
        .binary_search_by_key(&catalog_id, |&(id, _)| id)
        .ok()
        .map(|idx| INDOOR_758_ROLES[idx].1)
}

/// Clean-room FFXIV 7.58 outdoor furniture `catalog_id -> role_mask` table, sorted by `catalog_id`.
///
/// Bit legend: `YS`=YardStructure, `YF`=YardFlora, `YW`=YardWaterStone, `YL`=YardLighting,
/// `YB`=YardSeatingDining, `YD`=YardDecor, `YU`=YardUtility.
#[rustfmt::skip]
pub const OUTDOOR_758_ROLES: &[(u16, u16)] = &[
    (1,YD),(2,YF),(3,YW),(4,YU),(5,YL),(6,YB),(7,YB),(8,YB),(9,YB),(10,YB),(11,YB),(12,YS|YD),(13,YF),(14,YF),
    (15,YF),(16,YF),(17,YW),(18,YL),(19,YD),(20,YD),(21,YB),(22,YU),(23,YD),(24,YF|YL),(25,YL),(26,YL),(27,YW),
    (28,YL),(29,YW),(30,YW),(31,YD),(32,YD),(33,YD),(34,YL),(35,YF),(36,YF),(37,YF),(38,YF),(39,YF),(40,YL),
    (41,YU),(42,YB),(43,YB),(44,YU),(45,YU),(46,YU),(47,YU),(48,YL),(49,YB|YD),(50,YS),(51,YD),(52,YD),(53,YL|YD),
    (54,YF|YU),(55,YF|YU),(56,YF|YU),(57,YU),(58,YL),(59,YF|YD),(60,YF),(61,YF),(62,YF|YW),(63,YW),(64,YB|YL),
    (65,YS),(66,YS|YW),(67,YS|YW),(68,YS),(69,YS),(70,YF),(71,YW|YD),(72,YL|YD),(73,YF|YD),(74,YF|YL|YD),(75,YF),
    (76,YL),(77,YL),(78,YL),(79,YL),(80,YL),(81,YF|YL|YD),(82,YF|YL|YD),(83,YD),(84,YD),(85,YW),(86,YU),(87,YF),
    (88,YB),(89,YL),(90,YF),(91,YD),(92,YB),(93,YD),(94,YF|YD),(95,YF|YD),(96,YF|YD),(97,YD),(98,YD),(99,YW|YD),
    (100,YL),(101,YF|YD),(102,YW|YD),(103,YD),(104,YD),(105,YD),(106,YS|YU),(107,YS|YU),(108,YU),(109,YF|YL|YD),
    (110,YF|YL|YD),(111,YF|YL|YD),(112,YF),(113,YW),(114,YW),(115,YF),(116,YF),(117,YF),(118,YL),(119,YD),(120,YU),
    (121,YF),(122,YF),(123,YF),(124,YD),(125,YD),(126,YD),(127,YF),(128,YS|YF),(129,YW),(132,YB|YL),(133,YS|YW),
    (134,YU),(135,YF|YL),(136,YB),(137,YF),(138,YW),(139,YS),(140,YS),(141,YD),(142,YL),(143,YF),(144,YF),(145,YF),
    (146,YW),(147,YS|YD),(148,YF|YD),(149,YF),(150,YF),(151,YU),(152,YU),(153,YU),(154,YD),(155,YD),(156,YL|YD),
    (157,YL),(158,YF),(159,YB),(160,YD),(161,YD),(162,YF|YD),(163,YD),(164,YU),(165,YF),(166,YB),(167,YF|YD),
    (168,YD),(169,YD),(170,YU),(171,YL),(172,YS|YD),(173,YS|YF),(174,YF),(175,YL),(176,YW),(177,YF|YD),(178,YS|YF),
    (179,YF),(180,YW),(181,YD),(182,YB),(183,YF),(184,YF|YD),(185,YU),(186,YB),(187,YD),(189,YF),(190,YS|YF),
    (191,YL),(192,YB|YL),(193,YL|YD),(194,YW),(195,YS|YW),(196,YS),(197,YF),(198,YD),(199,YF),(202,YF),(203,YF),
    (206,YU),(207,YF|YL),(208,YL),(209,YW),(210,YS|YD),(211,YS),(212,YS),(213,YS),(214,YS),(215,YS|YF),(216,YS),
    (217,YS),(218,YS),(219,YS),(220,YS),(221,YS),(222,YS),(224,YS|YF),(226,YS),(227,YS),(228,YS),(229,YS),(230,YS),
    (231,YW),(232,YB),(233,YF),(234,YD),(235,YF),(236,YF),(237,YB),(238,YS|YD),(239,YS),(240,YS),(241,YS),(242,YF),
    (243,YU),(244,YW),(245,YS|YD),(246,YD),(247,YF),(248,YF),(249,YS),(250,YS|YD),(251,YD),(252,YU),(253,YS|YF),
    (254,YF|YW),(255,YL|YD),(256,YF),(257,YS),(258,YD),(259,YF),(260,YS|YD),(261,YD),(262,YD),(263,YB|YD),(264,YD),
    (265,YD),(266,YS|YD),(267,YD),(268,YL),(269,YD),(270,YF),(271,YS|YW),(272,YS|YF),(273,YB),(274,YS),(275,YS),
    (276,YF),(277,YD),(278,YS),(279,YS),(280,YS),(281,YL),(282,YW),(283,YL),(284,YS|YD),(285,YB|YF),(286,YS),
    (287,YB),(288,YF|YL),(289,YW),(290,YL),(291,YS),(292,YD),(293,YL|YD),(294,YS|YF),(295,YD),(296,YW),(297,YL),
    (298,YW),(299,YD),(300,YS|YB),(301,YB|YL),(302,YS),(303,YF),(304,YS|YF),(305,YS),(306,YB),(307,YB),(308,YS),
    (309,YW),(310,YL),(311,YB),(312,YW),(313,YF|YD),(314,YW),(315,YS|YF),(316,YD),(317,YL),(318,YL),(319,YF|YL|YD),
    (320,YL),(324,YS),(325,YS|YF),(326,YL),(327,YW),(328,YF),(330,YS|YD),(331,YL),(332,YW),(333,YW),(334,YF|YL),
    (335,YS|YD),(336,YD),(337,YD),(338,YF),(339,YS|YF),(340,YU),(341,YS|YB),(342,YS),(343,YF),(344,YL),(345,YF),
    (346,YF),(347,YS),(348,YS|YW),(349,YD),(350,YD),(351,YF),(352,YL),(353,YF),(354,YF|YL|YD),(355,YD),(356,YF),
    (357,YS|YF),(358,YS),(359,YF),(360,YW),(361,YD),(362,YL),(363,YF),(364,YD),(365,YF|YD),(366,YW),(367,YL),
    (368,YB|YL),(370,YS),(371,YS),(372,YU),(373,YS|YD),(374,YF),(375,YS),(376,YB),(377,YB),(378,YL),(379,YD),
    (380,YS),(381,YD),(382,YL),(383,YD),(384,YD),(385,YD),(387,YL),(388,YW),(389,YS),(390,YS|YW),(391,YS),(392,YL),
    (393,YD),(394,YD),
];

/// Binary-searches the audited 7.58 outdoor role table by `catalog_id`.
pub fn lookup_outdoor_758_role(catalog_id: u16) -> Option<u16> {
    OUTDOOR_758_ROLES
        .binary_search_by_key(&catalog_id, |&(id, _)| id)
        .ok()
        .map(|idx| OUTDOOR_758_ROLES[idx].1)
}

/// Computes the deterministic role bitmask for an indoor or outdoor furniture item.
///
/// Uses the domain-specific audited 7.58 role tables first, ORs in authoritative SQPack / SGB
/// lighting and special behavior signals, falls back cleanly for future patches (> 7.58), and
/// guarantees a non-zero `role_mask` within the item's scope bitspace.
pub fn classify_furniture_roles(input: &RoleClassifyInput<'_>) -> u16 {
    if input.domain == ZoneScope::Exterior {
        return classify_outdoor_roles(input);
    }
    let det = deterministic_signal_bits(input);
    if let Some(base) = lookup_indoor_758_role(input.catalog_id) {
        return base | det;
    }

    let mut mask = det | infer_fallback_roles(input);
    if mask == 0 {
        mask = fallback_category_role(input.category);
    }
    mask
}

fn classify_outdoor_roles(input: &RoleClassifyInput<'_>) -> u16 {
    let det = deterministic_outdoor_signal_bits(input);
    if let Some(base) = lookup_outdoor_758_role(input.catalog_id) {
        return base | det;
    }
    let mask = det | infer_outdoor_fallback_roles(input);
    if mask == 0 { YD } else { mask }
}

fn deterministic_outdoor_signal_bits(input: &RoleClassifyInput<'_>) -> u16 {
    let mut mask = 0u16;
    if input.has_sgb_light || input.has_lightshaft {
        mask |= YL;
    }
    match input.special {
        SpecialBehavior::GardenPatch => mask |= YF | YU,
        SpecialBehavior::ChocoboStable
        | SpecialBehavior::StrikingDummy { .. }
        | SpecialBehavior::MessageBook
        | SpecialBehavior::NpcPermit { .. } => mask |= YU,
        _ => {}
    }
    mask
}

fn infer_outdoor_fallback_roles(input: &RoleClassifyInput<'_>) -> u16 {
    let mut mask = 0u16;
    let sub_tags = infer_furniture_sub_tags_for_langs(
        input.name,
        input.name_lang,
        input.alias_name,
        input.alias_lang,
        input.special,
    );
    if (sub_tags & (FurnitureSubTags::LOFT | FurnitureSubTags::PARTITION | FurnitureSubTags::STAGE))
        != 0
    {
        mask |= YS;
    }
    if (sub_tags & FurnitureSubTags::LIGHTING) != 0 {
        mask |= YL;
    }
    if (sub_tags & FurnitureSubTags::SEATING) != 0 {
        mask |= YB;
    }
    let primary = fold_text(input.name);
    let alias = fold_text(input.alias_name);
    mask |= outdoor_name_roles(&primary, input.name_lang);
    if let Some(lang) = input.alias_lang {
        mask |= outdoor_name_roles(&alias, lang);
    }
    mask
}

fn outdoor_name_roles(folded: &str, lang: ExhLang) -> u16 {
    if folded.is_empty() {
        return 0;
    }
    let is_cjk =
        matches!(lang, ExhLang::Ja | ExhLang::Ko) || (lang == ExhLang::None && !folded.is_ascii());
    if is_cjk {
        outdoor_cjk_name_roles(folded)
    } else {
        outdoor_latin_name_roles(folded)
    }
}

fn outdoor_cjk_name_roles(folded: &str) -> u16 {
    let rules: &[(u16, &[&str])] = &[
        (
            YS,
            &[
                "ガゼボ",
                "デッキ",
                "ベランダ",
                "ブリッジ",
                "ゲート",
                "フェンス",
                "テント",
                "キャンプ",
                "露店",
                "屋台",
                "ショーウィンドウ",
                "정자",
                "데크",
                "다리",
                "대문",
                "텐트",
                "노점",
                "쇼윈도",
                "울타리",
            ],
        ),
        (
            YF,
            &[
                "ツリー",
                "プランター",
                "ガーデン",
                "トピアリー",
                "盆栽",
                "竹林",
                "柳",
                "나무",
                "화단",
                "화분",
                "대나무",
                "토피어리",
            ],
        ),
        (
            YW,
            &[
                "ポンド",
                "ファウンテン",
                "プール",
                "温泉",
                "井戸",
                "庭石",
                "噴水",
                "연못",
                "분수",
                "수영장",
                "온천",
                "우물",
                "정원석",
            ],
        ),
        (
            YB,
            &[
                "テーブル",
                "パラソル",
                "ピクニック",
                "キッチン",
                "ストーブ",
                "테이블",
                "파라솔",
                "피크닉",
                "주방",
            ],
        ),
        (
            YU,
            &[
                "エーテライト",
                "ポスト",
                "ダミー",
                "厩舎",
                "リテイナー",
                "에테라이트",
                "우편",
                "허수아비",
                "나무인형",
                "마구간",
                "집사",
            ],
        ),
    ];
    rules
        .iter()
        .filter(|(_, kws)| contains_any(folded, kws))
        .fold(0, |acc, &(bit, _)| acc | bit)
}

fn outdoor_latin_name_roles(folded: &str) -> u16 {
    let rules: &[(u16, &[&str])] = &[
        (
            YS,
            &[
                "gazebo",
                "deck",
                "bridge",
                "footbridge",
                "gate",
                "waygate",
                "fence",
                "wall",
                "tent",
                "camp",
                "stall",
                "pergola",
                "arbor",
                "trellis",
                "paving",
                "steps",
                "shelter",
                "window",
                "stage",
            ],
        ),
        (
            YF,
            &[
                "tree",
                "trees",
                "shrub",
                "hedge",
                "planter",
                "flower",
                "flowers",
                "plot",
                "patch",
                "topiary",
                "bamboo",
                "willow",
                "palm",
                "bonsai",
                "treehouse",
                "petal",
                "leaf",
            ],
        ),
        (
            YW,
            &[
                "pond", "fountain", "fount", "pool", "bath", "spring", "well", "creek", "canal",
                "aqueduct", "rock", "stone", "stones", "snow", "frost", "frozen", "crystal",
            ],
        ),
        (
            YB,
            &[
                "table", "parasol", "picnic", "grill", "bbq", "kitchen", "kiln", "swing",
                "cookpot", "mat",
            ],
        ),
        (
            YU,
            &[
                "aetheryte",
                "letter",
                "mailbox",
                "stable",
                "dummy",
                "retainer",
                "permit",
                "cartonnier",
                "counter",
            ],
        ),
    ];
    rules
        .iter()
        .filter(|(_, kws)| has_word_any(folded, kws))
        .fold(0, |acc, &(bit, _)| acc | bit)
}

fn deterministic_signal_bits(input: &RoleClassifyInput<'_>) -> u16 {
    let mut mask = 0u16;
    if input.has_sgb_light || input.has_lightshaft {
        mask |= L;
    }
    if input.has_lightshaft {
        mask |= W;
    }
    if input.category == PlacementCategory::Rug {
        mask |= F;
    }
    match input.special {
        SpecialBehavior::Food => mask |= P,
        SpecialBehavior::MaterialSlot { vase_kind: 3 } => mask |= S,
        SpecialBehavior::Aquarium { .. }
        | SpecialBehavior::Flowerpot
        | SpecialBehavior::MaterialSlot { vase_kind: 1 } => mask |= N,
        SpecialBehavior::MaterialSlot {
            vase_kind: 2 | 4..=7,
        } => mask |= F,
        SpecialBehavior::NpcPermit { .. }
        | SpecialBehavior::CraftingFacility { .. }
        | SpecialBehavior::Orchestrion
        | SpecialBehavior::Mannequin
        | SpecialBehavior::MessageBook
        | SpecialBehavior::TripleTriad
        | SpecialBehavior::AetherialWheel { .. }
        | SpecialBehavior::ChocoboStable
        | SpecialBehavior::StrikingDummy { .. } => mask |= U,
        SpecialBehavior::GardenPatch => mask |= N | U,
        SpecialBehavior::None
        | SpecialBehavior::InteractiveSwitch
        | SpecialBehavior::MaterialSlot { .. } => {}
    }
    mask
}

fn infer_fallback_roles(input: &RoleClassifyInput<'_>) -> u16 {
    let mut mask = 0u16;
    let sub_tags = infer_furniture_sub_tags_for_langs(
        input.name,
        input.name_lang,
        input.alias_name,
        input.alias_lang,
        input.special,
    );
    if (sub_tags & (FurnitureSubTags::LOFT | FurnitureSubTags::PARTITION | FurnitureSubTags::STAGE))
        != 0
    {
        mask |= S;
    }
    if (sub_tags & FurnitureSubTags::FAUX_WINDOW) != 0 {
        mask |= W;
    }
    if (sub_tags & FurnitureSubTags::LIGHTING) != 0 {
        mask |= L;
    }
    if (sub_tags & FurnitureSubTags::SEATING) != 0 {
        mask |= B;
    }

    if input.category == PlacementCategory::Table {
        mask |= T;
    }
    let primary = fold_text(input.name);
    let alias = fold_text(input.alias_name);
    mask |= fallback_name_roles(&primary, input.name_lang);
    if let Some(lang) = input.alias_lang {
        mask |= fallback_name_roles(&alias, lang);
    }
    if mask == 0 && input.category == PlacementCategory::Tabletop {
        mask |= P;
    }
    mask
}

fn fallback_name_roles(folded: &str, lang: ExhLang) -> u16 {
    if folded.is_empty() {
        return 0;
    }
    let mut mask = 0u16;
    let is_cjk =
        matches!(lang, ExhLang::Ja | ExhLang::Ko) || (lang == ExhLang::None && !folded.is_ascii());
    if is_cjk {
        if contains_any(folded, &["カーテン", "ブラインド", "커튼", "블라인드"]) {
            mask |= W;
        }
        if contains_any(
            folded,
            &[
                "テーブル",
                "デスク",
                "シェルフ",
                "キャビネット",
                "カウンター",
                "本棚",
                "테이블",
                "책상",
                "선반",
                "수납",
            ],
        ) {
            mask |= T;
        }
        if contains_any(
            folded,
            &[
                "鉢植",
                "プランター",
                "噴水",
                "池",
                "滝",
                "盆栽",
                "観葉",
                "화분",
                "식물",
                "분수",
                "연못",
            ],
        ) {
            mask |= N;
        }
        if contains_any(
            folded,
            &[
                "ポスター",
                "絵画",
                "肖像画",
                "タペストリー",
                "鏡",
                "時計",
                "포스터",
                "액자",
                "거울",
                "시계",
            ],
        ) {
            mask |= F;
        }
    } else {
        if has_word_any(
            folded,
            &["curtain", "curtains", "drape", "drapes", "blinds"],
        ) {
            mask |= W;
        }
        if has_word_any(
            folded,
            &[
                "table",
                "desk",
                "counter",
                "shelf",
                "shelves",
                "bookshelf",
                "bookcase",
                "cabinet",
                "cupboard",
                "wardrobe",
                "dresser",
                "showcase",
            ],
        ) && !folded.contains("table lamp")
            && !folded.contains("desk lamp")
        {
            mask |= T;
        }
        if has_word_any(
            folded,
            &[
                "potted",
                "planter",
                "tree",
                "flower",
                "flowers",
                "plant",
                "plants",
                "bonsai",
                "fountain",
                "pond",
                "waterfall",
                "garden",
                "bathtub",
                "wreath",
                "ivy",
            ],
        ) {
            mask |= N;
        }
        if has_word_any(
            folded,
            &[
                "poster",
                "painting",
                "portrait",
                "tapestry",
                "banner",
                "mirror",
                "clock",
                "phasmascape",
                "rug",
                "carpet",
                "mat",
            ],
        ) {
            mask |= F;
        }
    }
    mask
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|&kw| haystack.contains(kw))
}

fn has_word_any(folded: &str, words: &[&str]) -> bool {
    folded
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| !tok.is_empty() && words.contains(&tok))
}

const fn fallback_category_role(category: PlacementCategory) -> u16 {
    match category {
        PlacementCategory::Table => T,
        PlacementCategory::Tabletop => P,
        PlacementCategory::WallMounted | PlacementCategory::Rug => F,
        PlacementCategory::Floor => S,
        PlacementCategory::OutdoorFurnishing => N,
    }
}
