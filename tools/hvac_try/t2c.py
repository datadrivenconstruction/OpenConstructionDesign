# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t2')
p.call('route_mep',dict(title='Supply',kind='supply_air',level=1,system='Supply air',shape='rect',friction_pa_m=1.0,**{'from':{'port':'comp:1/Supply'}},to=[f'comp:{i}/Air' for i in range(2,8)]),show=900)
p.call('route_mep',dict(title='Extract',kind='exhaust_air',level=1,system='WC extract',friction_pa_m=1.0,**{'from':{'riser':[20,13]}},to=['comp:10/Air']),show=500)
p.call('route_mep',dict(title='Plenum',kind='exhaust_air',level=1,system='P',plenum=[2.6,3.4],**{'from':{'riser':[20,13]}},to=['comp:10/Air']),show=400)
p.call('elem_describe',{'ref':'comp:2'},show=600)
