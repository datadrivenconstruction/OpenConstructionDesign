// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an element is to a person looking at the building services: a service, the building
//! around it, or a small thing in the way. By the category of a component and by the class name
//! of an imported body, so own and imported models follow one rule.

use ddc_geom::component::{Category, Family};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    /// Plant, terminals, fittings, runs.
    Service,
    /// Walls, slabs, structure, stairs, anything without a better answer.
    Building,
    /// Furniture, planting, fasteners.
    Small,
}

/// Classes of distribution elements (IFC4X3, IFC4 and IFC2X3), without the `Ifc` prefix, and the
/// short names the importer gives the common ones; lower case, no spaces.
const SERVICES: &[&str] = &[
    "actuator", "airterminal", "airterminalbox", "airtoairheatrecovery", "alarm", "audiovisualappliance",
    "boiler", "burner", "cable", "cablecarrierfitting", "cablecarriersegment", "cablefitting", "cablesegment",
    "cabletray", "chiller", "coil", "communicationsappliance", "compressor", "condenser", "controller",
    "conveyorsegment", "cooledbeam", "coolingtower", "damper", "distributionboard", "distributionchamberelement",
    "distributioncontrolelement", "distributionelement", "distributionflowelement", "duct", "ductfitting",
    "ductsegment", "ductsilencer", "electricappliance", "electricdistributionboard", "electricdistributionpoint",
    "electricflowstoragedevice", "electricflowtreatmentdevice", "electricgenerator", "electricmotor",
    "electrictimecontrol", "energyconversiondevice", "engine", "evaporativecooler", "evaporator", "fan", "filter",
    "firesuppressionterminal", "flowcontroller", "flowfitting", "flowinstrument", "flowmeter", "flowmovingdevice",
    "flowsegment", "flowstoragedevice", "flowterminal", "flowtreatmentdevice", "heatexchanger", "humidifier",
    "interceptor", "junctionbox", "lamp", "lightfixture", "liquidterminal", "medicaldevice", "mepfitting",
    "mepsegment", "mepterminal", "mobiletelecommunicationsappliance", "motorconnection", "outlet", "pipe",
    "pipefitting", "pipesegment", "protectivedevice", "protectivedevicetrippingunit", "pump", "sanitaryterminal",
    "sensor", "signal", "solardevice", "spaceheater", "stackterminal", "switchingdevice", "tank", "transformer",
    "tubebundle", "unitarycontrolelement", "unitaryequipment", "valve", "wasteterminal",
];

const SMALL: &[&str] = &[
    "accessory", "discreteaccessory", "fastener", "furnishingelement", "furniture", "geographic",
    "geographicelement", "mechanicalfastener", "rebar", "rebarmesh", "reinforcingbar", "reinforcingmesh",
    "systemfurnitureelement",
];

impl Role {
    /// A component by its category, its connectors and the class it exports as: equipment that
    /// hangs on no network and is no distribution element (a lift, a crane) is the building's.
    pub fn of_family(f: &Family) -> Role {
        let class = Role::of_class(&f.ifc.0);
        match f.category {
            Category::Furniture
            | Category::Casework
            | Category::Planting
            | Category::Entourage
            | Category::Vehicle => Role::Small,
            _ if !f.connectors.is_empty() || class == Role::Service => Role::Service,
            Category::Plumbing
            | Category::Lighting
            | Category::AirTerminal
            | Category::Electrical
            | Category::PipeFitting
            | Category::DuctFitting => Role::Service,
            Category::Equipment
            | Category::Generic
            | Category::Door
            | Category::Window
            | Category::Stairs
            | Category::Structural => Role::Building,
        }
    }

    /// An imported body by the class or category it came with.
    pub fn of_class(name: &str) -> Role {
        let mut n: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        n.make_ascii_lowercase();
        let n = n.strip_prefix("ifc").unwrap_or(&n);
        if SERVICES.contains(&n) {
            Role::Service
        } else if SMALL.contains(&n) {
            Role::Small
        } else {
            Role::Building
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_by_any_spelling() {
        for s in ["IfcDuctSegment", "Duct", "Pipe fitting", "IFCVALVE", "Airterminal", "MEP segment", "Cable tray"] {
            assert_eq!(Role::of_class(s), Role::Service, "{s}");
        }
        for s in ["Furniture", "furniture", "IfcFurniture", "Rebar mesh"] {
            assert_eq!(Role::of_class(s), Role::Small, "{s}");
        }
        for s in ["Wall", "Slab", "Roof", "Generic", "Transport", "", "Стена"] {
            assert_eq!(Role::of_class(s), Role::Building, "{s}");
        }
    }

    #[test]
    fn the_lists_do_not_share_a_name() {
        assert!(SERVICES.iter().all(|s| !SMALL.contains(s)));
        assert!(SERVICES.iter().chain(SMALL).all(|s| s.chars().all(|c| c.is_ascii_lowercase())));
    }

    #[test]
    fn a_component_with_connectors_is_a_service() {
        let role = |rest: &str| Role::of_family(&Family::parse(&format!("family X\n{rest}")).expect("family text"));
        assert_eq!(role("category lighting\n"), Role::Service);
        assert_eq!(role("category furniture\n"), Role::Small);
        assert_eq!(role("category generic\n"), Role::Building);
        assert_eq!(role("category equipment\nifc IfcTransportElement ELEVATOR\n"), Role::Building);
        assert_eq!(role("category equipment\nifc IfcPump CIRCULATOR\n"), Role::Service);
        assert_eq!(
            role("category generic\nconnector Feed duct at(0, 0, 0) dir(0, 0, 1) size(100mm)\n"),
            Role::Service
        );
    }
}
